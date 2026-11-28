use crate::adapters::driven::dispatch::HttpDispatch;
use crate::adapters::ingest_auth::DeviceKeys;
use crate::kernel::actions::Actions;
use crate::kernel::devices::DeviceCatalog;
use crate::kernel::ingest::Ingest;
use crate::kernel::observations::Observations;
use crate::kernel::ports::{
    Alerts, BuildingDirectory, BuildingStore, Clock, Fanout, ObservationEvents, ReadingStore,
    RegistrationEvents, SensorStore, ThresholdStore,
};
use crate::kernel::readings::Readings;
use crate::kernel::registration::Registration;
use crate::kernel::registry::PluginRegistry;
use crate::kernel::sensors::Sensors;
use crate::kernel::simulation::Simulation;
use crate::kernel::thresholds::Thresholds;
use crate::types::sensor::Sensor;
use serde_json::Value;
use std::sync::Arc;

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
}

pub struct AppState {
    pub registry: Arc<PluginRegistry>,
    pub devices: Arc<DeviceCatalog>,
    pub pool: sqlx::PgPool,
    pub directory: Arc<dyn BuildingDirectory>,
    pub dispatch: Arc<HttpDispatch>,
    pub device_keys: DeviceKeys,
    pub ingest: Arc<Ingest>,
    pub observations: Observations,
    pub readings: Readings,
    pub thresholds: Thresholds,
    pub sensors: Sensors,
    pub actions: Actions,
    pub registration: Arc<Registration>,
    pub simulation: Simulation,
}

/// The stores and adapters the app is built from; `main.rs` and the API tests each pick theirs.
pub struct Dependencies {
    pub registry: Arc<PluginRegistry>,
    pub devices: Arc<DeviceCatalog>,
    pub pool: sqlx::PgPool,
    pub readings: Arc<dyn ReadingStore>,
    pub thresholds: Arc<dyn ThresholdStore>,
    pub sensors: Arc<dyn SensorStore>,
    pub buildings: Arc<dyn BuildingStore>,
    pub fanout: Arc<dyn Fanout>,
    pub alerts: Arc<dyn Alerts>,
    pub registration_events: Arc<dyn RegistrationEvents>,
    pub observation_events: Arc<dyn ObservationEvents>,
    pub directory: Arc<dyn BuildingDirectory>,
    pub dispatch: Arc<HttpDispatch>,
    pub clock: Arc<dyn Clock>,
    pub device_keys: DeviceKeys,
    pub simulation: Simulation,
}

impl AppState {
    /// Wires every use case from `dependencies`, so production and the API tests run the same app.
    pub fn new(dependencies: Dependencies) -> Self {
        let Dependencies {
            registry,
            devices,
            pool,
            readings,
            thresholds,
            sensors,
            buildings,
            fanout,
            alerts,
            registration_events,
            observation_events,
            directory,
            dispatch,
            clock,
            device_keys,
            simulation,
        } = dependencies;
        let ingest = Arc::new(Ingest {
            registry: registry.clone(),
            readings: readings.clone(),
            thresholds: thresholds.clone(),
            fanout,
            alerts,
            buildings: buildings.clone(),
            clock: clock.clone(),
        });
        Self {
            observations: Observations {
                events: observation_events,
                sensors: sensors.clone(),
                ingest: ingest.clone(),
            },
            readings: Readings {
                registry: registry.clone(),
                store: readings,
                clock,
            },
            thresholds: Thresholds {
                registry: registry.clone(),
                store: thresholds.clone(),
            },
            sensors: Sensors {
                devices: devices.clone(),
                store: sensors,
                buildings: buildings.clone(),
            },
            actions: Actions {
                registry: registry.clone(),
                dispatch: dispatch.clone(),
            },
            registration: Arc::new(Registration {
                buildings,
                thresholds,
                events: registration_events,
            }),
            ingest,
            registry,
            devices,
            pool,
            directory,
            dispatch,
            device_keys,
            simulation,
        }
    }

    pub async fn with_actions(&self, sensors: &[Sensor]) -> Vec<Value> {
        sensors
            .iter()
            .map(|sensor| {
                let declared = self.devices.actions_of(&sensor.sensor_type, &self.registry);
                let bound = self.dispatch.actions_for_sensor(sensor.driver.as_deref());
                let actions: Vec<String> = bound
                    .into_iter()
                    .filter(|action| declared.contains(&action.as_str()))
                    .collect();
                serde_json::json!({
                    "buildingId": sensor.building_id,
                    "roomId": sensor.room_id,
                    "sensorId": sensor.sensor_id,
                    "name": sensor.name,
                    "sensorType": sensor.sensor_type,
                    "actions": actions,
                })
            })
            .collect()
    }
}
