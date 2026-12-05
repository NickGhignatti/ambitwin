//! The fan-out, against a real Redis.
//!
//! This is the whole of dashboard's runtime job: subscribe to the raw telemetry
//! channel, decide which building channel a tick belongs on, and republish the
//! bytes untouched. `resolve_channel` is unit-tested in `src/tunnel.rs`, but the
//! loop around it — subscribe, decode, spawn, publish — ran nowhere until this
//! file existed, because a binary-only crate has no library for `tests/` to import.
//!
//! REDIS_URL and MONGO_URI select the servers; CI sets both.

mod support;

use std::time::Duration;

use dashboard::tunnel::start_telemetry_tunnel;
use support::{first_message_on, redis_url, state_with, tick};
use telemetry_schema::{RAW_CHANNEL, TelemetryEnvelope};

#[tokio::test]
async fn republishes_a_tick_onto_its_buildings_channel_byte_for_byte() {
    let state = state_with(&[("building-1", &["temperature"])]).await;
    start_telemetry_tunnel(redis_url(), state);

    let payload = tick("building-1");
    let envelope: TelemetryEnvelope = serde_json::from_str(&payload).unwrap();

    let got = first_message_on(&envelope.channel(), Duration::from_secs(5), payload.clone()).await;

    let got = got.expect("no tick arrived on the building channel");
    // Byte-for-byte: dashboard relays what telemetry published rather than
    // re-serialising, so a reading's fields stay owned by the plugin that made them.
    assert_eq!(got, payload);
}

#[tokio::test]
async fn drops_a_tick_for_a_building_with_no_preferences() {
    let state = state_with(&[]).await;
    start_telemetry_tunnel(redis_url(), state);

    let payload = tick("unknown-building");
    let envelope: TelemetryEnvelope = serde_json::from_str(&payload).unwrap();

    let got = first_message_on(&envelope.channel(), Duration::from_secs(2), payload).await;

    assert!(
        got.is_none(),
        "a building with no preferences must not be forwarded, got {got:?}"
    );
}

/// A non-envelope message must not kill the loop: the hot path skips it and keeps
/// serving, or one malformed publish would stop every building's telemetry.
#[tokio::test]
async fn survives_a_message_that_is_not_a_tick() {
    let state = state_with(&[("building-1", &["temperature"])]).await;
    start_telemetry_tunnel(redis_url(), state);

    let client = redis::Client::open(redis_url()).unwrap();
    let mut conn = client.get_multiplexed_async_connection().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let _: redis::RedisResult<()> = redis::cmd("PUBLISH")
        .arg(RAW_CHANNEL)
        .arg("not a tick envelope")
        .query_async(&mut conn)
        .await;

    let payload = tick("building-1");
    let envelope: TelemetryEnvelope = serde_json::from_str(&payload).unwrap();
    let got = first_message_on(&envelope.channel(), Duration::from_secs(5), payload.clone()).await;

    assert_eq!(
        got.expect("the tunnel stopped after a malformed message"),
        payload
    );
}
