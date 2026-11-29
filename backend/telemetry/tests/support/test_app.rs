use axum::Router;
use axum::body::Body;
use axum::http::{Request, Response, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::Arc;
use telemetry::adapters::driven::dispatch::HttpDispatch;
use telemetry::adapters::driven::postgres::{PgBuildings, PgReadings, PgSensors, PgThresholds};
use telemetry::adapters::driven::simulators::HttpSimulators;
use telemetry::adapters::ingest_auth::{
    DeviceKeys, IngestKey, SIGNATURE_HEADER, TIMESTAMP_HEADER, collector_message,
};
use telemetry::kernel::devices::DeviceCatalog;
use telemetry::kernel::fakes::{
    FakeAlerts, FakeDirectory, FakeEvents, FakeFanout, FakeObservationEvents, FixedClock,
};
use telemetry::kernel::ports::SensorStore;
use telemetry::kernel::registry::PluginRegistry;
use telemetry::kernel::simulation::Simulation;
use telemetry::state::{AppState, Dependencies};
use tower::ServiceExt;

pub struct TestApp {
    pub router: Router,
    pub ingest_key: IngestKey,
    pub pool: PgPool,
    pub alerts: Arc<FakeAlerts>,
    pub fanout: Arc<FakeFanout>,
    pub observations: Arc<FakeObservationEvents>,
}

pub const INGEST_SECRET: &str = "test-ingest-secret-0123456789abcdef";
pub const MASTER_KEY: &str = "test-device-master-key-0123456789abcdef";

pub const BINDINGS: &str = r#"{
  "tp-simulator": {
    "setTarget": { "path": "/control/receive", "fields": { "target": "value" } },
    "increase":  { "path": "/control/step", "fields": {} }
  }
}"#;

pub async fn test_app(pool: PgPool, domains: Vec<&str>) -> TestApp {
    test_app_with_simulators(pool, domains, "").await
}

/// `simulators` is a `SIMULATORS` value; blank configures none.
pub async fn test_app_with_simulators(
    pool: PgPool,
    domains: Vec<&str>,
    simulators: &str,
) -> TestApp {
    let registry = Arc::new(PluginRegistry::new(telemetry::plugins::all()).unwrap());

    let devices = Arc::new(DeviceCatalog::new(telemetry::plugins::devices(), &registry).unwrap());
    let sensors: Arc<dyn SensorStore> = Arc::new(PgSensors::new(pool.clone()));
    let buildings = Arc::new(PgBuildings::new(pool.clone()));
    let ingest_key = IngestKey::new(INGEST_SECRET).unwrap();
    let device_keys = DeviceKeys::new(MASTER_KEY, Some(INGEST_SECRET), buildings.clone()).unwrap();
    let alerts = Arc::new(FakeAlerts::default());
    let fanout = Arc::new(FakeFanout::default());
    let observations = Arc::new(FakeObservationEvents::default());
    let (simulators, simulator_specs) = HttpSimulators::from_json(simulators).unwrap();
    let simulation = Simulation::new(
        simulator_specs,
        Arc::new(simulators),
        sensors.clone(),
        buildings.clone(),
        &devices,
    )
    .unwrap();

    let state = Arc::new(AppState::new(Dependencies {
        registry,
        devices,
        pool: pool.clone(),
        readings: Arc::new(PgReadings::new(pool.clone())),
        thresholds: Arc::new(PgThresholds::new(pool.clone())),
        sensors,
        buildings,
        fanout: fanout.clone(),
        alerts: alerts.clone(),
        registration_events: Arc::new(FakeEvents::default()),
        observation_events: observations.clone(),
        directory: Arc::new(FakeDirectory {
            domains: domains.iter().map(|d| (*d).to_owned()).collect(),
            refuse: false,
        }),
        dispatch: Arc::new(HttpDispatch::from_json(pool.clone(), BINDINGS).unwrap()),
        clock: Arc::new(FixedClock::default()),
        device_keys,
        simulation,
    }));

    TestApp {
        router: telemetry::router(state),
        ingest_key,
        pool,
        alerts,
        fanout,
        observations,
    }
}

pub fn claims_with(memberships: Vec<(&str, &str)>) -> String {
    let payload = json!({
        "sub": "u1",
        "memberships": memberships.iter().map(|(domain, role)| json!({
            "domain": domain, "role": role
        })).collect::<Vec<_>>(),
    });
    STANDARD.encode(payload.to_string())
}

impl TestApp {
    pub async fn send(&self, request: Request<Body>) -> Response<Body> {
        self.router.clone().oneshot(request).await.unwrap()
    }

    pub async fn get(&self, uri: &str, claims: Option<&str>) -> (StatusCode, Value) {
        let mut builder = Request::builder().method("GET").uri(uri);
        if let Some(claims) = claims {
            builder = builder.header("x-gateway-claims", claims);
        }
        let response = self.send(builder.body(Body::empty()).unwrap()).await;
        read_json(response).await
    }

    pub async fn send_json(
        &self,
        method: &str,
        uri: &str,
        claims: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json");
        if let Some(claims) = claims {
            builder = builder.header("x-gateway-claims", claims);
        }
        let response = self
            .send(builder.body(Body::from(body.to_string())).unwrap())
            .await;
        read_json(response).await
    }

    pub async fn ingest(&self, body: Value) -> (StatusCode, Value) {
        let raw = body.to_string();
        let signature = self.ingest_key.sign(raw.as_bytes());
        self.ingest_signed(&raw, &signature).await
    }

    pub async fn ingest_signed(&self, raw: &str, signature: &str) -> (StatusCode, Value) {
        self.post_signed("/ingest", raw, signature).await
    }

    /// Posts `raw` to `/observations`, signed with `key`.
    pub async fn observe_with(&self, key: &str, raw: &str) -> (StatusCode, Value) {
        let signature = IngestKey::new(key).unwrap().sign(raw.as_bytes());
        self.post_signed("/observations", raw, &signature).await
    }

    pub async fn post_signed(&self, uri: &str, raw: &str, signature: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json")
            .header(SIGNATURE_HEADER, signature)
            .body(Body::from(raw.to_owned()))
            .unwrap();
        read_json(self.send(request).await).await
    }

    /// `GET /collector` for every building, signed with the shared key at `timestamp` (unix s).
    pub async fn collector_at(&self, timestamp: i64) -> (StatusCode, Value) {
        self.collector_as(INGEST_SECRET, None, timestamp).await
    }

    /// `GET /collector`, signed with `key` for `building` at `timestamp` (unix seconds).
    pub async fn collector_as(
        &self,
        key: &str,
        building: Option<&str>,
        timestamp: i64,
    ) -> (StatusCode, Value) {
        let stamp = timestamp.to_string();
        let message = collector_message(building, &stamp);
        let uri = match building {
            Some(building) => format!("/collector?buildingId={building}"),
            None => "/collector".to_owned(),
        };
        let request = Request::builder()
            .method("GET")
            .uri(uri)
            .header(
                SIGNATURE_HEADER,
                IngestKey::new(key).unwrap().sign(message.as_bytes()),
            )
            .header(TIMESTAMP_HEADER, stamp)
            .body(Body::empty())
            .unwrap();
        read_json(self.send(request).await).await
    }

    /// Posts `body` to ingest, signed with `key` instead of the shared one.
    pub async fn ingest_with(&self, key: &str, body: Value) -> (StatusCode, Value) {
        let raw = body.to_string();
        let signature = IngestKey::new(key).unwrap().sign(raw.as_bytes());
        self.ingest_signed(&raw, &signature).await
    }

    pub async fn ingest_unsigned(&self, body: Value) -> (StatusCode, Value) {
        self.send_json("POST", "/ingest", None, body).await
    }
}

async fn read_json(response: Response<Body>) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, body)
}
