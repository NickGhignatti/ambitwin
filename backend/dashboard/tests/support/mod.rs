//! Helpers shared by the tunnel tests: a state, a tick, and a round trip through Redis.

use std::time::Duration;

use dashboard::state::AppState;
use futures::StreamExt;
use mongodb::{Client, Collection, options::ClientOptions};
use telemetry_schema::RAW_CHANNEL;

pub fn redis_url() -> String {
    std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1/".to_string())
}

/// The tunnel reads only the in-memory maps: the collection is a handle that never connects.
pub async fn state_with(preferences: &[(&str, &[&str])]) -> AppState {
    let uri =
        std::env::var("MONGO_URI").unwrap_or_else(|_| "mongodb://127.0.0.1:27017".to_string());
    let options = ClientOptions::parse(&uri).await.unwrap();
    let client = Client::with_options(options).unwrap();
    let collection: Collection<dashboard::models::PreferenceDocument> =
        client.database("ambitwin_test").collection("tunnel_prefs");

    let state = AppState::new(collection, "http://127.0.0.1:1".to_string());
    for (building, columns) in preferences {
        state.building_columns.insert(
            (*building).to_string(),
            columns.iter().map(|column| (*column).to_string()).collect(),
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

/// Publishes `publish` on the raw channel; the first message on `channel`, or `None` after `timeout`.
pub async fn first_message_on(channel: &str, timeout: Duration, publish: String) -> Option<String> {
    let client = redis::Client::open(redis_url()).unwrap();
    let mut pubsub = client.get_async_pubsub().await.unwrap();
    pubsub.subscribe(channel).await.unwrap();

    // let the tunnel's subscription land first, or the tick reaches nobody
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
        .map(|message| message.get_payload::<String>().unwrap())
}
