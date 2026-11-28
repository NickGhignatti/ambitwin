use crate::adapters::driving::kafka_loop::{self, Disposition, MessageHandler};
use crate::adapters::metrics::record_occupancy;
use crate::adapters::topics::ESTIMATED_OCCUPANCY_TOPIC;
use crate::kernel::occupancy::Occupancy;
use crate::types::error::DomainError;
use async_trait::async_trait;
use rdkafka::ClientConfig;
use std::sync::Arc;
use tokio::task::JoinHandle;
use twin_schema::EstimatedOccupancy;

pub const GROUP_ID: &str = "estimated-occupancy";

pub fn spawn(brokers: &str, occupancy: Arc<Occupancy>) -> JoinHandle<()> {
    let mut config = ClientConfig::new();
    config
        .set("bootstrap.servers", brokers)
        .set("group.id", GROUP_ID)
        // counts are history: after an outage, store what the topic still holds
        .set("auto.offset.reset", "earliest")
        // twin creates the topic; until then only a metadata refresh shows it
        .set("topic.metadata.refresh.interval.ms", "10000");
    kafka_loop::spawn(ESTIMATED_OCCUPANCY_TOPIC, config, occupancy)
}

#[async_trait]
impl MessageHandler for Occupancy {
    /// Stores one message; one that can never be stored is dropped, a store failure is retried.
    /// A retry is safe: a reading read twice is dropped on insert.
    async fn handle(&self, payload: Option<&[u8]>) -> Disposition {
        let parsed = payload.map(serde_json::from_slice::<EstimatedOccupancy>);
        let Some(Ok(counts)) = parsed else {
            log::error!("unreadable room counts dropped");
            record_occupancy("invalid");
            return Disposition::Settled;
        };
        match self.accept(&counts).await {
            Ok(_) => {
                record_occupancy("stored");
                Disposition::Settled
            }
            Err(error @ (DomainError::Validation(_) | DomainError::Rejected(_))) => {
                log::error!("room counts of {} refused: {error}", counts.building_id);
                record_occupancy("invalid");
                Disposition::Settled
            }
            Err(error) => {
                log::error!("room counts of {} not stored: {error}", counts.building_id);
                record_occupancy("retried");
                Disposition::Retry
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::fakes::{
        FakeAlerts, FakeBuildings, FakeFanout, FakeReadings, FakeThresholds, FixedClock,
        fake_metric,
    };
    use crate::kernel::ingest::Ingest;
    use crate::kernel::ports::{
        Alerts, BuildingStore, Clock, Fanout, ReadingStore, ThresholdStore,
    };
    use crate::kernel::registry::PluginRegistry;
    use serde_json::Value;

    const FIXTURE: &str = include_str!("../../../../../schemas/fixtures/estimated-occupancy.json");

    fn occupancy(readings: FakeReadings) -> (Occupancy, Arc<FakeReadings>) {
        let readings = Arc::new(readings);
        let registry = PluginRegistry::new(vec![fake_metric("estimated_occupancy")]).unwrap();
        let occupancy = Occupancy {
            ingest: Arc::new(Ingest {
                registry: Arc::new(registry),
                readings: readings.clone() as Arc<dyn ReadingStore>,
                thresholds: Arc::new(FakeThresholds::default()) as Arc<dyn ThresholdStore>,
                fanout: Arc::new(FakeFanout::default()) as Arc<dyn Fanout>,
                alerts: Arc::new(FakeAlerts::default()) as Arc<dyn Alerts>,
                buildings: Arc::new(FakeBuildings::default()) as Arc<dyn BuildingStore>,
                clock: Arc::new(FixedClock::default()) as Arc<dyn Clock>,
            }),
        };
        (occupancy, readings)
    }

    fn bodies(group: &str) -> Vec<Vec<u8>> {
        let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
        fixture[group]
            .as_array()
            .unwrap()
            .iter()
            .map(|case| case["body"].to_string().into_bytes())
            .collect()
    }

    #[tokio::test]
    async fn every_tick_the_fixture_pins_is_stored_and_settled() {
        let (occupancy, readings) = occupancy(FakeReadings::default());

        for body in bodies("cases") {
            assert_eq!(occupancy.handle(Some(&body)).await, Disposition::Settled);
        }
        assert_eq!(readings.inserted.lock().unwrap().len(), 2);
    }

    // Rereading gives the same answer, so a message that cannot parse would block the topic.
    #[tokio::test]
    async fn every_tick_the_fixture_rejects_is_dropped_unstored() {
        let (occupancy, readings) = occupancy(FakeReadings::default());

        for body in bodies("rejected") {
            assert_eq!(occupancy.handle(Some(&body)).await, Disposition::Settled);
        }
        assert_eq!(occupancy.handle(None).await, Disposition::Settled);
        assert!(readings.inserted.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_store_that_refuses_is_retried() {
        let (occupancy, _) = occupancy(FakeReadings {
            refuse: true,
            ..Default::default()
        });

        let body = &bodies("cases")[0];
        assert_eq!(occupancy.handle(Some(body)).await, Disposition::Retry);
    }
}
