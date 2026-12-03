use axum::Router;
use axum::routing::{get, post};

pub mod adapters;
pub mod domain;
pub mod service;
pub mod state;

use state::AppState;

pub fn build_router(state: AppState) -> Router {
    use adapters::driving::http_api::controllers::*;
    use adapters::metrics::{health, metrics_handler};

    let rate_limiter = state.rate_limiter.clone();
    // a handler taking `GatewayClaims` is the auth check; the rest are public
    Router::new()
        .route("/health", get(health))
        .route("/health/", get(health))
        .route("/metrics", get(metrics_handler))
        .route("/metrics/", get(metrics_handler))
        .route("/public-key", get(public_key))
        .route("/subscribe", post(subscribe))
        .route("/preferences", get(get_preferences).post(update_preference))
        .route("/preferences/{account_name}", get(get_preferences))
        .route("/trigger", post(trigger_alert))
        .layer(axum::middleware::from_fn_with_state(
            rate_limiter,
            adapters::ratelimit::rate_limit,
        ))
        .layer(axum::middleware::from_fn(adapters::metrics::track_metrics))
        .with_state(state)
}
