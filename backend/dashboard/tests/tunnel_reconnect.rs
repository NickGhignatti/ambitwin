//! The tunnel survives Redis dropping its connection.
//!
//! Own test binary on purpose: `CLIENT KILL TYPE pubsub` drops every subscriber on
//! the server, and cargo runs one test binary at a time, so no other test is hit.

mod support;

use std::time::Duration;

use dashboard::tunnel::start_telemetry_tunnel;
use support::{first_message_on, redis_url, state_with, tick};
use telemetry_schema::TelemetryEnvelope;

#[tokio::test]
async fn relays_again_after_redis_drops_the_subscription() {
    let state = state_with(&[("building-1", &["temperature"])]).await;
    start_telemetry_tunnel(redis_url(), state);
    tokio::time::sleep(Duration::from_millis(300)).await;

    let client = redis::Client::open(redis_url()).unwrap();
    let mut connection = client.get_multiplexed_async_connection().await.unwrap();
    let _: () = redis::cmd("CLIENT")
        .arg(&["KILL", "TYPE", "pubsub"])
        .query_async(&mut connection)
        .await
        .unwrap();
    // longer than the tunnel's reconnect delay
    tokio::time::sleep(Duration::from_secs(2)).await;

    let payload = tick("building-1");
    let envelope: TelemetryEnvelope = serde_json::from_str(&payload).unwrap();
    let got = first_message_on(&envelope.channel(), Duration::from_secs(5), payload.clone()).await;

    assert_eq!(
        got.expect("the tunnel did not come back after the drop"),
        payload
    );
}
