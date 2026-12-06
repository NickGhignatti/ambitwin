use axum::http::StatusCode;
use axum::response::IntoResponse;
use prometheus::{Encoder, IntCounter, TextEncoder, register_int_counter};
use prometheus::{Histogram, register_histogram};
use std::sync::LazyLock;

pub static FANOUT_LATENCY_MS: LazyLock<Histogram> = LazyLock::new(|| {
    register_histogram!(
        "telemetry_fanout_latency_ms",
        "Latency from sensor ingestion to dashboard fan-out (ms)",
        vec![5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0]
    )
    .expect("metric can be created")
});

pub static EVENTS_RECEIVED: LazyLock<IntCounter> = LazyLock::new(|| {
    register_int_counter!(
        "telemetry_events_received_total",
        "Raw telemetry events received from telemetry:raw"
    )
    .expect("metric can be created")
});

pub static EVENTS_PUBLISHED: LazyLock<IntCounter> = LazyLock::new(|| {
    register_int_counter!(
        "telemetry_events_published_total",
        "Telemetry events forwarded to a building channel"
    )
    .expect("metric can be created")
});

/// `GET /metrics`: every registered metric, in Prometheus text format.
pub async fn metrics_handler() -> impl IntoResponse {
    let encoder = TextEncoder::new();
    let mut buffer = Vec::new();
    encoder
        .encode(&prometheus::gather(), &mut buffer)
        .expect("metrics encode");
    let content_type = encoder.format_type().to_owned();
    ([(axum::http::header::CONTENT_TYPE, content_type)], buffer)
}

pub async fn health() -> impl IntoResponse {
    StatusCode::OK
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    async fn rendered_body() -> String {
        let response = metrics_handler().await.into_response();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn exposes_the_telemetry_counters() {
        // touch the statics so they register; only presence is checked
        EVENTS_RECEIVED.inc();
        EVENTS_PUBLISHED.inc();

        let text = rendered_body().await;

        assert!(text.contains("telemetry_events_received_total"));
        assert!(text.contains("telemetry_events_published_total"));
    }

    // registration panics on a bad name: catch it here, not on the first tick in prod
    #[tokio::test]
    async fn registers_the_fanout_latency_histogram() {
        FANOUT_LATENCY_MS.observe(12.0);

        let text = rendered_body().await;

        assert!(text.contains("telemetry_fanout_latency_ms"));
        // The buckets are the SLO boundaries this histogram exists to report on.
        assert!(text.contains("telemetry_fanout_latency_ms_bucket"));
    }

    #[tokio::test]
    async fn health_reports_ok() {
        let response = health().await.into_response();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn serves_prometheus_text_content_type() {
        let response = metrics_handler().await.into_response();
        let content_type = response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .expect("content-type header present")
            .to_str()
            .unwrap();
        assert!(content_type.starts_with("text/plain"));
    }
}
