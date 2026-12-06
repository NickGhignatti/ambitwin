//! The tunnel survives Redis dropping either of its connections.
//!
//! Own test binary on purpose: `CLIENT KILL TYPE` drops every such client on the
//! server, and cargo runs one test binary at a time, so no other test is hit.

mod support;

use std::time::Duration;

use dashboard::tunnel::start_telemetry_tunnel;
use redis::AsyncCommands;
use support::{first_message_on, redis_url, state_with, tick};
use telemetry_schema::{RAW_CHANNEL, TelemetryEnvelope};

/// Kills every Redis client of `client_type` except the caller, then lets the tunnel recover.
async fn kill_redis_clients(client_type: &str) {
    let client = redis::Client::open(redis_url()).unwrap();
    let mut connection = client.get_multiplexed_async_connection().await.unwrap();
    let _: () = redis::cmd("CLIENT")
        .arg(&["KILL", "TYPE", client_type])
        .query_async(&mut connection)
        .await
        .unwrap();
    // a dead publisher shows only on its next write: spend one tick on it
    let _: () = connection
        .publish(RAW_CHANNEL, tick("building-1"))
        .await
        .unwrap();
    // longer than the tunnel's reconnect delay
    tokio::time::sleep(Duration::from_secs(2)).await;
}

// one test, not two: each kill would hit the other's connections
#[tokio::test]
async fn relays_again_after_redis_drops_the_subscription_or_the_publisher() {
    let state = state_with(&[("building-1", &["temperature"])]).await;
    start_telemetry_tunnel(redis_url(), state);
    tokio::time::sleep(Duration::from_millis(300)).await;

    // pubsub: the listening connection, normal: the publishing one
    for client_type in ["pubsub", "normal"] {
        kill_redis_clients(client_type).await;

        let payload = tick("building-1");
        let envelope: TelemetryEnvelope = serde_json::from_str(&payload).unwrap();
        let got =
            first_message_on(&envelope.channel(), Duration::from_secs(5), payload.clone()).await;

        assert_eq!(
            got.unwrap_or_else(|| panic!("no tick after killing the {client_type} connection")),
            payload
        );
    }
}
