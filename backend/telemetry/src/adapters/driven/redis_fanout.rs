use crate::adapters::metrics;
use crate::kernel::ports::Fanout;
use crate::types::reading::Reading;
use async_trait::async_trait;
use redis::AsyncCommands;
use redis::aio::MultiplexedConnection;
use serde_json::Value;
use telemetry_schema::{RAW_CHANNEL, TelemetryEnvelope, TelemetryReading};

pub struct RedisFanout {
    connection: MultiplexedConnection,
}

impl RedisFanout {
    pub async fn connect(url: &str) -> anyhow::Result<Self> {
        let client = redis::Client::open(url)?;
        let connection = client.get_multiplexed_async_connection().await?;
        Ok(Self { connection })
    }

    async fn publish(&self, channel: &str, payload: &Value) -> &'static str {
        // Cloned per publish, not locked: MultiplexedConnection shares one
        // socket and pipelines concurrent commands. A Mutex here would make
        // every ingest wait a full round trip for the one before it.
        let mut connection = self.connection.clone();
        let published: redis::RedisResult<()> =
            connection.publish(channel, payload.to_string()).await;
        match published {
            Ok(()) => "ok",
            Err(error) => {
                log::error!("failed to publish on {channel}: {error}");
                "error"
            }
        }
    }
}

fn telemetry_json(reading: &Reading) -> Value {
    let wire = TelemetryReading {
        metric: reading.metric.clone(),
        room_id: reading.room_id.clone(),
        ts_ms: reading.ts_ms,
        value: reading.value,
    };
    serde_json::to_value(wire).expect("a reading always serialises")
}

fn telemetry_batch_json(building_id: &str, ingested_at_ms: i64, readings: &[Reading]) -> Value {
    let envelope = TelemetryEnvelope {
        building_id: building_id.to_owned(),
        ingested_at_ms,
        readings: readings.iter().map(telemetry_json).collect(),
    };
    serde_json::to_value(envelope).expect("an envelope always serialises")
}

#[async_trait]
impl Fanout for RedisFanout {
    async fn publish_telemetry(
        &self,
        building_id: &str,
        ingested_at_ms: i64,
        readings: &[Reading],
    ) {
        if readings.is_empty() {
            return;
        }
        let tick = telemetry_batch_json(building_id, ingested_at_ms, readings);
        let outcome = self.publish(RAW_CHANNEL, &tick).await;
        metrics::record_telemetry_published(outcome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(metric: &str, value: f64) -> Reading {
        Reading {
            metric: metric.to_owned(),
            building_id: "b1".to_owned(),
            room_id: "r1".to_owned(),
            ts_ms: 1_699_999_000_000,
            value,
        }
    }

    #[test]
    fn a_batch_is_one_envelope_carrying_every_reading_of_the_tick() {
        let body = telemetry_batch_json(
            "b1",
            1_700_000_000_000,
            &[reading("temperature", 21.5), reading("co2", 612.0)],
        );

        assert_eq!(body["buildingId"], "b1");
        assert_eq!(body["ingestedAt"], 1_700_000_000_000i64);
        assert!(
            body.get("type").is_none(),
            "`type` belongs only to a reading"
        );
        let reading = &body["readings"][1];
        assert_eq!(reading["type"], "co2");
        assert_eq!(reading["roomId"], "r1");
        assert_eq!(reading["value"], 612.0);
        assert!(
            reading.get("buildingId").is_none(),
            "the envelope owns the building"
        );
    }

    const WIRE: &str = include_str!("../../../../../schemas/fixtures/telemetry-envelope.json");

    fn readings_of(tick: &Value) -> Vec<Reading> {
        tick["readings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| Reading {
                metric: r["type"].as_str().unwrap().to_owned(),
                building_id: tick["buildingId"].as_str().unwrap().to_owned(),
                room_id: r["roomId"].as_str().unwrap().to_owned(),
                ts_ms: r["timestamp"].as_i64().unwrap(),
                value: r["value"].as_f64().unwrap(),
            })
            .collect()
    }

    #[test]
    fn every_tick_is_published_as_the_fixture_byte_for_byte() {
        let wire: Value = serde_json::from_str(WIRE).unwrap();
        for case in wire["cases"].as_array().unwrap() {
            let tick = &case["body"];
            assert_eq!(
                telemetry_batch_json(
                    tick["buildingId"].as_str().unwrap(),
                    tick["ingestedAt"].as_i64().unwrap(),
                    &readings_of(tick),
                ),
                case["body"],
                "{}",
                case["name"]
            );
        }
    }
}
