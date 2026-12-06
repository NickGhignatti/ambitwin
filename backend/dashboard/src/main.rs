use axum::{
    Router,
    routing::{get, post},
};
use env_logger::Env;
use log::info;
use std::env;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};

use dashboard::{api, infra, state::AppState, tunnel};

async fn shutdown_signal() {
    let mut terminate = signal(SignalKind::terminate()).expect("SIGTERM handler is installable");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(Env::default().default_filter_or("info")).init();

    let mongo_uri =
        env::var("MONGO_URI").unwrap_or_else(|_| "mongodb://localhost:27017".to_string());

    let collection = infra::db::connect(&mongo_uri)
        .await
        .expect("Failed to connect to MongoDB");

    let twin_url =
        env::var("DIGITAL_TWIN_URL").unwrap_or_else(|_| "http://digital-twin:3000".to_string());
    let state = AppState::new(collection.clone(), twin_url);
    for doc in infra::db::load_all(&collection)
        .await
        .expect("Failed to load preferences from MongoDB")
    {
        if let Some(cards) = doc.cards {
            state.building_cards.insert(doc.building_id.clone(), cards);
        }
        state
            .building_columns
            .insert(doc.building_id, doc.allowed_columns);
    }

    let redis_url = env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1/".to_string());

    tunnel::start_telemetry_tunnel(redis_url, state.clone());

    let app = Router::new()
        .route("/health", get(infra::metrics::health))
        .route("/", get(api::dashboard::get_metric_catalog))
        .route(
            "/preferences/{building_id}",
            get(api::data::get_preferences).post(api::data::update_preferences),
        )
        .route(
            "/preferences/{building_id}/cards",
            get(api::cards::get_cards).put(api::cards::put_cards),
        )
        .route(
            "/preferences/init/{building_id}",
            post(api::init::init_building_preferences),
        )
        .route("/metrics", get(infra::metrics::metrics_handler))
        .with_state(state);

    let port = env::var("PORT").unwrap_or_else(|_| "3000".to_string());
    let listener = TcpListener::bind(format!("0.0.0.0:{port}")).await?;
    info!("dashboard listening on port {port}");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}
