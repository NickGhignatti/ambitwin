use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;
use telemetry::adapters::driven::building_cache::CachedBuildings;
use telemetry::adapters::driven::dispatch::HttpDispatch;
use telemetry::adapters::driven::kafka_producer::KafkaEvents;
use telemetry::adapters::driven::postgres::{PgBuildings, PgReadings, PgSensors, PgThresholds};
use telemetry::adapters::driven::redis_fanout::RedisFanout;
use telemetry::adapters::driven::simulators::HttpSimulators;
use telemetry::adapters::driven::threshold_cache::CachedThresholds;
use telemetry::adapters::driven::twin_directory::TwinDirectory;
use telemetry::adapters::driving::{kafka_consumer, occupancy_consumer};
use telemetry::adapters::health::probe_exit_code;
use telemetry::adapters::ingest_auth::DeviceKeys;
use telemetry::kernel::devices::DeviceCatalog;
use telemetry::kernel::occupancy::Occupancy;
use telemetry::kernel::ports::{BuildingStore, SensorStore};
use telemetry::kernel::registry::PluginRegistry;
use telemetry::kernel::simulation::Simulation;
use telemetry::plugins;
use telemetry::state::{AppState, Dependencies, SystemClock};

const BINDINGS: &str = include_str!("../bindings.json");

fn env_or(key: &str, fallback: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| fallback.to_owned())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    env_logger::init();

    let port = env_or("PORT", "3000");
    // healthcheck mode runs first: a probe must not need the database to answer
    if let Some(code) = probe_exit_code(&port).await {
        std::process::exit(code);
    }

    let database_url = std::env::var("DATABASE_URL")?;
    let master_key = std::env::var("TELEMETRY_DEVICE_MASTER_KEY")?;
    // Dev and simulators only: signs for any building. Production leaves it unset.
    let shared_key = std::env::var("TELEMETRY_INGEST_SECRET")
        .ok()
        .filter(|secret| !secret.is_empty());
    let redis_url = env_or("REDIS_URL", "redis://redis:6379");
    let brokers = env_or("KAFKA_BROKERS", "kafka:9092");
    let twin_url = env_or("DIGITAL_TWIN_URL", "http://digital-twin:3000");

    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(&database_url)
        .await?;
    sqlx::migrate!("./migrations").run(&pool).await?;

    let registry =
        Arc::new(PluginRegistry::new(plugins::all()).map_err(|error| anyhow::anyhow!(error))?);

    let devices = Arc::new(
        DeviceCatalog::new(plugins::devices(), &registry)
            .map_err(|error| anyhow::anyhow!(error))?,
    );
    let sensors: Arc<dyn SensorStore> = Arc::new(PgSensors::new(pool.clone()));
    // one instance: a re-registration must reach the names cache ingest reads
    let buildings: Arc<dyn BuildingStore> = Arc::new(CachedBuildings::new(Arc::new(
        PgBuildings::new(pool.clone()),
    )));
    // uncached: a rotated key must stop working on every replica at once
    let device_keys = DeviceKeys::new(
        &master_key,
        shared_key.as_deref(),
        Arc::new(PgBuildings::new(pool.clone())),
    )?;
    let (simulators, simulator_specs) = HttpSimulators::from_json(&env_or("SIMULATORS", ""))?;
    let simulation = Simulation::new(
        simulator_specs,
        Arc::new(simulators),
        sensors.clone(),
        buildings.clone(),
        &devices,
    )
    .map_err(|error| anyhow::anyhow!(error))?;
    let kafka = Arc::new(KafkaEvents::connect(&brokers).await?);

    let state = Arc::new(AppState::new(Dependencies {
        registry,
        devices,
        pool: pool.clone(),
        readings: Arc::new(PgReadings::new(pool.clone())),
        // one instance: writes must pass the cache that reads use
        thresholds: Arc::new(CachedThresholds::new(Arc::new(PgThresholds::new(
            pool.clone(),
        )))),
        sensors,
        buildings,
        fanout: Arc::new(RedisFanout::connect(&redis_url).await?),
        alerts: kafka.clone(),
        registration_events: kafka.clone(),
        observation_events: kafka,
        directory: Arc::new(TwinDirectory::new(twin_url)),
        dispatch: Arc::new(HttpDispatch::from_json(pool.clone(), BINDINGS)?),
        clock: Arc::new(SystemClock),
        device_keys,
        simulation,
    }));

    kafka_consumer::spawn(
        &brokers,
        kafka_consumer::GROUP_ID,
        state.registration.clone(),
    );
    occupancy_consumer::spawn(
        &brokers,
        Arc::new(Occupancy {
            ingest: state.ingest.clone(),
        }),
    );

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await?;
    log::info!("telemetry listening on {port}");
    axum::serve(listener, telemetry::router(state))
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}

/// Resolves on SIGTERM, which docker and kubernetes send to stop the container, or on ctrl-c.
async fn shutdown() {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("SIGTERM handler is installable");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
    log::info!("shutting down");
}
