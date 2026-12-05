use crate::infra::metrics;
use crate::state::AppState;
use dashmap::DashMap;
use futures::StreamExt;
use log::{error, info, warn};
use redis::AsyncCommands;
use redis::aio::MultiplexedConnection;
use std::time::Duration;
use telemetry_schema::{RAW_CHANNEL, TelemetryEnvelope};

const RECONNECT_DELAY: Duration = Duration::from_secs(1);

/// Spawns the relay from `telemetry:raw` to each known building's channel and returns at once.
/// A Redis failure, at start-up or later, is logged and retried after `RECONNECT_DELAY`.
pub fn start_telemetry_tunnel(redis_url: String, state: AppState) {
    tokio::spawn(async move {
        loop {
            if let Err(error) = relay(&redis_url, &state).await {
                error!("telemetry tunnel: {error}");
            }
            tokio::time::sleep(RECONNECT_DELAY).await;
        }
    });
}

/// Relays ticks until Redis ends the subscription; `Err` when Redis cannot be reached or refuses a write.
async fn relay(redis_url: &str, state: &AppState) -> redis::RedisResult<()> {
    let client = redis::Client::open(redis_url)?;
    let mut publish_conn = client.get_multiplexed_async_connection().await?;
    let mut pubsub = client.get_async_pubsub().await?;
    pubsub.subscribe(RAW_CHANNEL).await?;
    let mut stream = pubsub.on_message();

    while let Some(msg) = stream.next().await {
        let Ok(payload) = msg.get_payload::<String>() else {
            continue;
        };

        let envelope: TelemetryEnvelope = match serde_json::from_str(&payload) {
            Ok(envelope) => envelope,
            Err(e) => {
                info!("Raw telemetry is not a tick envelope, skipping: {e}");
                continue;
            }
        };

        // in line, not spawned: one building's ticks keep their order
        process_and_publish(&envelope, payload, state, &mut publish_conn).await?;
    }
    warn!("telemetry subscription ended, reconnecting");
    Ok(())
}

/// Decides which `telemetry:filtered:*` channel to forward a tick to, or `None` to drop it.
fn resolve_channel(
    envelope: &TelemetryEnvelope,
    building_preferences: &DashMap<String, Vec<String>>,
) -> Option<String> {
    if !building_preferences.contains_key(&envelope.building_id) {
        info!(
            "No preferences found for building {}, skipping",
            envelope.building_id
        );
        return None;
    }

    // No metric filtering: every sensor metric a known building emits is forwarded;
    // which columns the dashboard displays is a client concern.
    Some(envelope.channel())
}

/// Publishes one tick to its building's channel and counts it; `Err` when Redis refuses the write.
async fn process_and_publish(
    envelope: &TelemetryEnvelope,
    payload: String,
    state: &AppState,
    publish_conn: &mut MultiplexedConnection,
) -> redis::RedisResult<()> {
    metrics::EVENTS_RECEIVED.inc();

    let Some(channel) = resolve_channel(envelope, &state.building_preferences) else {
        return Ok(());
    };

    // sent as received: a reading's fields belong to the plugin that made them
    publish_conn.publish::<_, _, ()>(&channel, payload).await?;

    let ingested_at = envelope.ingested_at_ms;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(ingested_at);
    metrics::FANOUT_LATENCY_MS.observe((now_ms - ingested_at).max(0) as f64);

    metrics::EVENTS_PUBLISHED.inc();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::resolve_channel;
    use dashmap::DashMap;
    use serde_json::json;
    use telemetry_schema::TelemetryEnvelope;

    fn envelope(raw: serde_json::Value) -> TelemetryEnvelope {
        serde_json::from_value(raw).expect("tick parses")
    }

    fn tick(building_id: &str, metric: &str) -> TelemetryEnvelope {
        envelope(json!({
            "buildingId": building_id,
            "ingestedAt": 1_700_000_000_000i64,
            "readings": [{ "type": metric, "value": 22 }],
        }))
    }

    fn prefs(entries: &[(&str, &[&str])]) -> DashMap<String, Vec<String>> {
        let map = DashMap::new();
        for (building, cols) in entries {
            map.insert(
                building.to_string(),
                cols.iter().map(|c| c.to_string()).collect(),
            );
        }
        map
    }

    #[test]
    fn a_tick_carries_its_building_its_time_and_its_readings() {
        let parsed = tick("bldg-1", "temperature");
        assert_eq!(parsed.building_id, "bldg-1");
        assert_eq!(parsed.ingested_at_ms, 1_700_000_000_000);
        assert_eq!(parsed.readings.len(), 1);
    }

    #[test]
    fn a_message_that_is_not_a_tick_never_becomes_one() {
        for raw in [
            json!({ "buildingId": "bldg-1", "ingestedAt": 1 }),
            json!({ "buildingId": "bldg-1", "ingestedAt": 1, "readings": 42 }),
            json!({ "ingestedAt": 1, "readings": [] }),
            json!({ "buildingId": 42, "ingestedAt": 1, "readings": [] }),
            json!({ "buildingId": "bldg-1", "readings": [] }),
            json!({}),
        ] {
            assert!(
                serde_json::from_value::<TelemetryEnvelope>(raw.clone()).is_err(),
                "{raw} must not parse as a tick"
            );
        }
    }

    #[test]
    fn routes_a_tick_to_its_own_building_channel() {
        let map = prefs(&[("bldg-1", &["temperature"])]);
        assert_eq!(
            resolve_channel(&tick("bldg-1", "temperature"), &map),
            Some("telemetry:filtered:bldg-1".to_string())
        );
    }

    #[test]
    fn forwards_any_metric_for_a_known_building() {
        // The dashboard column set doesn't gate telemetry: an unlisted metric
        // is still forwarded (display filtering is the client's job).
        let map = prefs(&[("bldg-1", &["temperature"])]);
        assert_eq!(
            resolve_channel(&tick("bldg-1", "air_quality"), &map),
            Some("telemetry:filtered:bldg-1".to_string())
        );
    }

    #[test]
    fn drops_a_tick_for_a_building_with_no_preferences() {
        let map = prefs(&[("bldg-1", &["temperature"])]);
        assert_eq!(
            resolve_channel(&tick("bldg-unknown", "temperature"), &map),
            None
        );
    }

    #[test]
    fn does_not_leak_a_tick_into_another_building_channel() {
        // bldg-1 allows temperature; the tick is for bldg-2 (which has no prefs).
        // The pre-fix bug fanned this out to bldg-1's channel — assert it does not.
        let map = prefs(&[("bldg-1", &["temperature"])]);
        assert_eq!(resolve_channel(&tick("bldg-2", "temperature"), &map), None);
    }

    #[test]
    fn routes_to_the_correct_building_when_multiple_are_subscribed() {
        let map = prefs(&[("bldg-1", &["temperature"]), ("bldg-2", &["temperature"])]);
        assert_eq!(
            resolve_channel(&tick("bldg-2", "temperature"), &map),
            Some("telemetry:filtered:bldg-2".to_string())
        );
    }
}
