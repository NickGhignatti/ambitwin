use std::sync::atomic::{AtomicUsize, Ordering};

use notification::adapters::driven::persistence::db;

static DATABASE_COUNT: AtomicUsize = AtomicUsize::new(0);

/// An empty database named `{prefix}{n}`, new for each call.
pub async fn fresh_database(prefix: &str) -> mongodb::Database {
    let base =
        std::env::var("MONGO_URI").unwrap_or_else(|_| "mongodb://localhost:27017".to_string());
    let index = DATABASE_COUNT.fetch_add(1, Ordering::SeqCst);
    let uri = format!("{}/{prefix}{index}", base.trim_end_matches('/'));
    db::connect(&uri).await.unwrap().drop().await.unwrap();
    db::connect(&uri).await.unwrap()
}
