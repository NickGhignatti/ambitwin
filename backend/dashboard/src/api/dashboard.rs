use axum::{Json, response::IntoResponse};
use futures::future::join_all;
use log::error;
use std::sync::LazyLock;
use std::time::Duration;

use crate::infra::claims::GatewayClaims;
use crate::infra::discovery::discover_services;
use telemetry_schema::{MetricContract, MetricsDiscoveryResponse};

/// `GET /`: the metric catalog merged from every `*_METRICS_URL` source.
// claims unused: any signed-in caller sees the same catalog
pub async fn get_metric_catalog(_claims: GatewayClaims) -> impl IntoResponse {
    let metrics = collect_metrics(discover_services(std::env::vars())).await;
    Json(serde_json::json!({ "metrics": metrics })).into_response()
}

// one pool for every request; a hung source cannot stall the catalog past 2 s
static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .expect("reqwest client builds")
});

/// One source's `/contracts`, with `source` filled when missing; empty when it cannot be read.
async fn fetch_service_metrics(service_url: &str) -> Vec<MetricContract> {
    let url = format!("{service_url}/contracts");
    let answer: reqwest::Result<MetricsDiscoveryResponse> =
        async { CLIENT.get(&url).send().await?.json().await }.await;
    let (metrics, default_source) = match answer {
        Ok(MetricsDiscoveryResponse::ServiceContract(contract)) => {
            (contract.metrics, contract.service)
        }
        Ok(MetricsDiscoveryResponse::Metrics(metrics)) => (metrics, service_url.to_string()),
        Err(error) => {
            error!("cannot read metrics from {url}: {error}");
            return Vec::new();
        }
    };
    metrics
        .into_iter()
        .map(|mut metric| {
            metric.source.get_or_insert_with(|| default_source.clone());
            metric
        })
        .collect()
}

async fn collect_metrics(service_urls: Vec<String>) -> Vec<MetricContract> {
    let per_service = join_all(service_urls.iter().map(|url| fetch_service_metrics(url))).await;
    // merged in source order: the first copy of a duplicate wins
    let mut catalog = Vec::new();
    for metric in per_service.into_iter().flatten() {
        push_unique_metric(&mut catalog, metric);
    }
    catalog
}

fn push_unique_metric(possible_metrics: &mut Vec<MetricContract>, metric: MetricContract) {
    if possible_metrics.iter().any(|existing| {
        existing.kind == metric.kind
            && existing.interface == metric.interface
            && existing.source == metric.source
    }) {
        return;
    }

    possible_metrics.push(metric);
}

#[cfg(test)]
mod tests {
    use super::{get_metric_catalog, push_unique_metric};
    use crate::api::testing::claims;
    use axum::body::to_bytes;
    use axum::response::IntoResponse;

    use telemetry_schema::{LimitContract, MetricContract};

    /// The body is always a `metrics` array, even with no source configured.
    #[tokio::test]
    async fn returns_a_metrics_array_even_with_no_services_discovered() {
        let response = get_metric_catalog(claims()).await.into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(
            body.get("metrics")
                .and_then(|metrics| metrics.as_array())
                .is_some(),
            "expected a metrics array, got {body}"
        );
    }

    fn metric(source: &str) -> MetricContract {
        metric_with("temperature", "ITemperature", source)
    }

    fn metric_with(kind: &str, interface: &str, source: &str) -> MetricContract {
        MetricContract {
            kind: kind.to_string(),
            label: format!("Label {}", kind),
            interface: interface.to_string(),
            unit: None,
            actions: vec![],
            limit: LimitContract::default(),
            aggregation: None,
            source: Some(source.to_string()),
        }
    }

    #[test]
    fn push_unique_metric_ignores_exact_duplicates() {
        let mut possible_metrics = Vec::new();
        let duplicate = metric("telemetry");

        push_unique_metric(&mut possible_metrics, duplicate.clone());
        push_unique_metric(&mut possible_metrics, duplicate);

        assert_eq!(possible_metrics.len(), 1);
    }

    #[test]
    fn push_unique_metric_keeps_same_kind_with_different_interface() {
        let mut metrics = Vec::new();
        push_unique_metric(
            &mut metrics,
            metric_with("temperature", "ITemperatureV1", "svc"),
        );
        push_unique_metric(
            &mut metrics,
            metric_with("temperature", "ITemperatureV2", "svc"),
        );
        assert_eq!(metrics.len(), 2);
    }

    #[test]
    fn push_unique_metric_keeps_same_metric_from_different_services() {
        let mut possible_metrics = Vec::new();

        push_unique_metric(&mut possible_metrics, metric("telemetry"));
        push_unique_metric(&mut possible_metrics, metric("air-service"));

        assert_eq!(possible_metrics.len(), 2);
    }

    use super::collect_metrics;
    use serde_json::json;
    use std::time::Duration;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// Mounts a `GET /contracts` response on a fresh mock server and returns it.
    async fn mock_contracts(body: serde_json::Value) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/contracts"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
        server
    }

    #[tokio::test]
    async fn collects_bare_array_response_and_backfills_source_from_url() {
        let server = mock_contracts(json!([{
            "kind": "temperature",
            "label": "Temperature",
            "interface": "ITemperature",
            "fields": []
        }]))
        .await;

        let metrics = collect_metrics(vec![server.uri()]).await;

        assert_eq!(metrics.len(), 1);
        assert_eq!(metrics[0].kind, "temperature");
        assert_eq!(metrics[0].source.as_deref(), Some(server.uri().as_str()));
    }

    #[tokio::test]
    async fn collects_service_contract_response_and_backfills_source_from_service_name() {
        let server = mock_contracts(json!({
            "service": "telemetry",
            "metrics": [{
                "kind": "co2",
                "label": "CO2",
                "interface": "IAirQuality",
                "fields": []
            }]
        }))
        .await;

        let metrics = collect_metrics(vec![server.uri()]).await;

        assert_eq!(metrics.len(), 1);
        assert_eq!(metrics[0].source.as_deref(), Some("telemetry"));
    }

    #[tokio::test]
    async fn dedupes_identical_metrics_returned_by_one_service() {
        let server = mock_contracts(json!({
            "service": "telemetry",
            "metrics": [
                { "kind": "temperature", "label": "T", "interface": "ITemperature", "fields": [] },
                { "kind": "temperature", "label": "T", "interface": "ITemperature", "fields": [] }
            ]
        }))
        .await;

        let metrics = collect_metrics(vec![server.uri()]).await;

        assert_eq!(metrics.len(), 1);
    }

    #[tokio::test]
    async fn skips_service_returning_unparseable_body() {
        // nothing mounted: wiremock answers 404 with a body that does not parse
        let server = MockServer::start().await;
        let metrics = collect_metrics(vec![server.uri()]).await;
        assert!(metrics.is_empty());
    }

    #[tokio::test]
    async fn keeps_reachable_service_when_another_is_unreachable() {
        let server = mock_contracts(json!([{
            "kind": "temperature",
            "label": "Temperature",
            "interface": "ITemperature",
            "fields": []
        }]))
        .await;

        // nothing listens on port 1
        let metrics = collect_metrics(vec!["http://127.0.0.1:1".to_string(), server.uri()]).await;

        assert_eq!(metrics.len(), 1);
        assert_eq!(metrics[0].kind, "temperature");
    }

    #[tokio::test]
    async fn skips_service_that_exceeds_timeout() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/contracts"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_secs(5))
                    .set_body_json(json!([])),
            )
            .mount(&server)
            .await;

        let metrics = collect_metrics(vec![server.uri()]).await;
        assert!(metrics.is_empty());
    }
}
