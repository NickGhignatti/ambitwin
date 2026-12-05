//! Helpers shared by the tunnel tests: a state, a tick, and a round trip through Redis.

use std::time::Duration;

use dashboard::state::AppState;
use futures::StreamExt;
use mongodb::{Client, Collection, options::ClientOptions};
use telemetry_schema::RAW_CHANNEL;

pub fn redis_url() -> String {
    std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1/".to_string())
}

/// AppState needs a Mongo collection, but the tunnel never touches it — the
/// preference map it consults is in memory. This is a handle, not a live query.
pub async fn state_with(preferences: &[(&str, &[&str])]) -> AppState {
    let uri =
        std::env::var("MONGO_URI").unwrap_or_else(|_| "mongodb://127.0.0.1:27017".to_string());
    let opts = ClientOptions::parse(&uri).await.unwrap();
    let client = Client::with_options(opts).unwrap();
    let col: Collection<dashboard::models::PreferenceDocument> =
        client.database("ambitwin_test").collection("tunnel_prefs");

    let state = AppState::new(col, "http://127.0.0.1:1".to_string());
    for (building, columns) in preferences {
        state.building_preferences.insert(
            (*building).to_string(),
            columns.iter().map(|c| (*c).to_string()).collect(),
        );
    }
    state
}

pub fn tick(building_id: &str) -> String {
    serde_json::json!({
        "buildingId": building_id,
        "ingestedAt": 1_700_000_000_000i64,
        "readings": [{"type": "temperature", "roomId": "room-1", "temperature": 21.5}]
    })
    .to_string()
}

/// Subscribes to `channel`, runs `f`, and returns the first message to arrive
/// (or None once `timeout` passes without one).
pub async fn first_message_on(channel: &str, timeout: Duration, publish: String) -> Option<String> {
    let client = redis::Client::open(redis_url()).unwrap();
    let mut pubsub = client.get_async_pubsub().await.unwrap();
    pubsub.subscribe(channel).await.unwrap();

    // Give the tunnel's own subscription time to land before publishing, or the
    // tick is broadcast to nobody and the test races its own setup.
    tokio::time::sleep(Duration::from_millis(300)).await;

    let mut conn = client.get_multiplexed_async_connection().await.unwrap();
    let _: redis::RedisResult<()> = redis::cmd("PUBLISH")
        .arg(RAW_CHANNEL)
        .arg(&publish)
        .query_async(&mut conn)
        .await;

    let mut stream = pubsub.on_message();
    tokio::time::timeout(timeout, stream.next())
        .await
        .ok()
        .flatten()
        .map(|msg| msg.get_payload::<String>().unwrap())
}
