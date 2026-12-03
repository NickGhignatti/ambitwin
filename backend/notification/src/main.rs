use env_logger::Env;
use log::{error, info};
use std::env;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;

use notification::adapters::driven::persistence::db;
use notification::adapters::driven::persistence::preferences::MongoPreferences;
use notification::adapters::driven::persistence::subscriptions::MongoSubscriptions;
use notification::adapters::driven::push::WebPushSender;
use notification::adapters::driven::redis_bus::RedisBus;
use notification::adapters::driven::twin::TwinDirectory;
use notification::adapters::driving::alert_listener;
use notification::adapters::ratelimit::RateLimiter;
use notification::build_router;
use notification::service::alerts::Alerts;
use notification::service::ports::SystemClock;
use notification::service::preferences::Preferences;
use notification::service::push::Push;
use notification::state::AppState;

fn env_or(name: &str, default: &str) -> String {
    env::var(name).unwrap_or_else(|_| default.to_string())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[tokio::main]
async fn main() {
    env_logger::Builder::from_env(Env::default().default_filter_or("info")).init();

    let mongo_uri = env_or("MONGO_URI", "mongodb://localhost:27017/notificationdb");
    let redis_url = env_or("REDIS_URL", "redis://localhost:6379");
    let twin_url = env_or("DIGITAL_TWIN_URL", "http://localhost:3000");
    let brokers = env_or("KAFKA_BROKERS", "kafka:9092");
    let vapid_public_key = env::var("VAPID_PUBLIC_KEY").unwrap_or_default();
    let vapid_private_key = env::var("VAPID_PRIVATE_KEY").unwrap_or_default();

    let database = db::connect(&mongo_uri)
        .await
        .expect("Failed to connect to MongoDB");
    let bus = Arc::new(
        RedisBus::connect(&redis_url)
            .await
            .expect("Failed to connect to Redis"),
    );

    let subscriptions = Arc::new(MongoSubscriptions::new(&database));
    let stored_preferences = Arc::new(MongoPreferences::new(&database));
    match stored_preferences.switch_on_new_metrics_once().await {
        Ok(switched) => info!("Switched new alert metrics on for {switched} preference records"),
        Err(e) => error!("Switching new alert metrics on failed: {e:?}"),
    }
    let sender = Arc::new(WebPushSender::new(&vapid_public_key, &vapid_private_key));

    let push = Arc::new(Push::new(
        subscriptions.clone(),
        stored_preferences.clone(),
        sender,
    ));
    let preferences = Arc::new(Preferences::new(subscriptions, stored_preferences));
    let alerts = Arc::new(Alerts::new(
        bus.clone(),
        bus,
        Arc::new(TwinDirectory::new(twin_url)),
        push,
        Arc::new(SystemClock),
    ));

    tokio::spawn(alert_listener::listen(brokers, alerts.clone()));

    let state = AppState {
        alerts,
        preferences,
        vapid_public_key,
        rate_limiter: RateLimiter::new(true),
    };

    let app = build_router(state);
    let port = env_or("PORT", "3000");
    let listener = TcpListener::bind(format!("0.0.0.0:{port}"))
        .await
        .unwrap_or_else(|error| panic!("Failed to bind to port {port}: {error}"));
    info!("Notification Service started on port {port}");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .expect("Failed to serve");
}
