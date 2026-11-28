use async_trait::async_trait;
use std::sync::Mutex;
use telemetry::kernel::ports::{
    Alerts, BuildingDirectory, Clock, Fanout, ObservationEvents, RegistrationEvents,
};
use telemetry::types::event::AlertPayload;
use telemetry::types::reading::Reading;

pub struct StubDirectory {
    pub domains: Vec<String>,
}

#[async_trait]
impl BuildingDirectory for StubDirectory {
    async fn domains_of(&self, _building_id: &str, _claims: &str) -> anyhow::Result<Vec<String>> {
        Ok(self.domains.clone())
    }
}

#[derive(Default)]
pub struct StubFanout {
    pub published: Mutex<Vec<Reading>>,
    pub batches: Mutex<Vec<Vec<Reading>>>,
}

#[async_trait]
impl Fanout for StubFanout {
    async fn publish_telemetry(
        &self,
        _building_id: &str,
        _ingested_at_ms: i64,
        readings: &[Reading],
    ) {
        self.batches.lock().unwrap().push(readings.to_vec());
        self.published
            .lock()
            .unwrap()
            .extend(readings.iter().cloned());
    }
}

#[derive(Default)]
pub struct StubAlerts {
    pub published: Mutex<Vec<AlertPayload>>,
}

#[async_trait]
impl Alerts for StubAlerts {
    async fn publish_breach(&self, alert: &AlertPayload) {
        self.published.lock().unwrap().push(alert.clone());
    }
}

#[derive(Default)]
pub struct StubObservations {
    pub published: Mutex<Vec<(String, Vec<u8>)>>,
}

#[async_trait]
impl ObservationEvents for StubObservations {
    async fn publish_observations(&self, building_id: &str, body: &[u8]) -> anyhow::Result<()> {
        self.published
            .lock()
            .unwrap()
            .push((building_id.to_owned(), body.to_vec()));
        Ok(())
    }
}

#[derive(Default)]
pub struct StubEvents;

#[async_trait]
impl RegistrationEvents for StubEvents {
    async fn publish_completed(
        &self,
        _building_id: &str,
        _outcome: Result<(), String>,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

pub struct StubClock(pub i64);

impl Default for StubClock {
    fn default() -> Self {
        Self(1_700_000_000_000)
    }
}

impl Clock for StubClock {
    fn now_ms(&self) -> i64 {
        self.0
    }
}
