use crate::kernel::ports::ThresholdStore;
use crate::kernel::registry::PluginRegistry;
use crate::types::error::DomainError;
use crate::types::plugin::Metric;
use crate::types::threshold::{Bounds, TemperatureLimits};
use std::collections::BTreeMap;
use std::sync::Arc;

pub struct Thresholds {
    pub registry: Arc<PluginRegistry>,
    pub store: Arc<dyn ThresholdStore>,
}

impl Thresholds {
    fn plugin(&self, metric: &str) -> Result<&Metric, DomainError> {
        self.registry
            .get(metric)
            .ok_or_else(|| DomainError::NotFound(format!("unknown sensor type: {metric}")))
    }

    fn check(&self, metric: &str, patch: &Bounds) -> Result<(), DomainError> {
        let plugin = self.plugin(metric)?;
        for (key, value) in patch {
            if !plugin.descriptor.limit.has(key) {
                return Err(DomainError::Validation(format!(
                    "{key}: not an end of {metric}'s limit."
                )));
            }
            if value.as_f64().is_none() {
                return Err(DomainError::Validation(format!(
                    "{key}: must be a finite number."
                )));
            }
        }
        Ok(())
    }

    pub async fn building_bounds(
        &self,
        metric: &str,
        building_id: &str,
    ) -> Result<Option<Bounds>, DomainError> {
        self.plugin(metric)?;
        Ok(self.store.building_bounds(building_id, metric).await?)
    }

    /// `room_id: None` sets the building's own limit, which every room without one falls back to.
    pub async fn update(
        &self,
        metric: &str,
        building_id: &str,
        room_id: Option<&str>,
        patch: &Bounds,
    ) -> Result<Bounds, DomainError> {
        self.check(metric, patch)?;
        Ok(self
            .store
            .upsert(building_id, room_id, metric, patch)
            .await?)
    }

    /// Checks every patch before writing any, so one bad end rejects the whole set.
    pub async fn update_rooms(
        &self,
        metric: &str,
        building_id: &str,
        patches: &BTreeMap<String, Bounds>,
    ) -> Result<BTreeMap<String, Bounds>, DomainError> {
        for patch in patches.values() {
            self.check(metric, patch)?;
        }

        let mut stored = BTreeMap::new();
        for (room_id, patch) in patches {
            stored.insert(
                room_id.clone(),
                self.store
                    .upsert(building_id, Some(room_id), metric, patch)
                    .await?,
            );
        }
        Ok(stored)
    }

    pub async fn temperature_limits(
        &self,
        building_id: &str,
    ) -> Result<Option<TemperatureLimits>, DomainError> {
        Ok(self.store.temperature_limits(building_id).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::fakes::{FakeThresholds, fake_metric, row};
    use serde_json::json;

    struct Harness {
        store: Arc<FakeThresholds>,
        thresholds: Thresholds,
    }

    fn harness(store: FakeThresholds) -> Harness {
        let store = Arc::new(store);
        let registry = Arc::new(PluginRegistry::new(vec![fake_metric("fake")]).unwrap());
        let thresholds = Thresholds {
            registry,
            store: store.clone() as Arc<dyn ThresholdStore>,
        };
        Harness { store, thresholds }
    }

    fn bounds(value: serde_json::Value) -> Bounds {
        value.as_object().cloned().unwrap()
    }

    #[tokio::test]
    async fn updating_a_room_threshold_is_readable_back_at_room_scope() {
        let h = harness(FakeThresholds::default());
        h.thresholds
            .update("fake", "b1", Some("r1"), &bounds(json!({ "max": 30.0 })))
            .await
            .unwrap();
        let resolved = h.store.resolve("b1", &[("fake", "r1")]).await.unwrap()[0]
            .clone()
            .unwrap();
        assert_eq!(resolved["max"], 30.0);
    }

    #[tokio::test]
    async fn updating_a_room_threshold_leaves_the_building_threshold_untouched() {
        let h = harness(FakeThresholds::with(vec![row(
            "b1",
            None,
            "fake",
            json!({ "max": 25.0 }),
        )]));
        h.thresholds
            .update("fake", "b1", Some("r1"), &bounds(json!({ "max": 30.0 })))
            .await
            .unwrap();
        let building = h
            .thresholds
            .building_bounds("fake", "b1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(building["max"], 25.0);
        let other_room = h.store.resolve("b1", &[("fake", "r9")]).await.unwrap()[0]
            .clone()
            .unwrap();
        assert_eq!(other_room["max"], 25.0);
    }

    #[tokio::test]
    async fn updating_a_building_threshold_upserts_when_no_row_exists() {
        let h = harness(FakeThresholds::default());
        assert!(
            h.thresholds
                .building_bounds("fake", "b1")
                .await
                .unwrap()
                .is_none()
        );
        let stored = h
            .thresholds
            .update("fake", "b1", None, &bounds(json!({ "max": 25.0 })))
            .await
            .unwrap();
        assert_eq!(stored["max"], 25.0);
        assert_eq!(
            h.thresholds
                .building_bounds("fake", "b1")
                .await
                .unwrap()
                .unwrap()["max"],
            25.0
        );
    }

    #[tokio::test]
    async fn an_update_merges_into_the_bounds_already_stored() {
        let h = harness(FakeThresholds::with(vec![row(
            "b1",
            None,
            "fake",
            json!({ "max": 25.0 }),
        )]));
        let stored = h
            .thresholds
            .update("fake", "b1", None, &bounds(json!({ "min": 18.0 })))
            .await
            .unwrap();
        assert_eq!(stored["max"], 25.0);
        assert_eq!(stored["min"], 18.0);
    }

    #[tokio::test]
    async fn an_unknown_sensor_type_is_not_found() {
        let h = harness(FakeThresholds::default());
        assert!(matches!(
            h.thresholds
                .building_bounds("noise", "b1")
                .await
                .unwrap_err(),
            DomainError::NotFound(_)
        ));
        assert!(matches!(
            h.thresholds
                .update("noise", "b1", None, &bounds(json!({ "max": 1.0 })))
                .await
                .unwrap_err(),
            DomainError::NotFound(_)
        ));
        assert!(h.store.rows.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_bound_key_the_plugin_does_not_declare_is_rejected() {
        let h = harness(FakeThresholds::default());
        let error = h
            .thresholds
            .update("fake", "b1", None, &bounds(json!({ "maxTemp": 25.0 })))
            .await
            .unwrap_err();
        assert!(matches!(error, DomainError::Validation(_)));
        assert!(h.store.rows.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_non_numeric_bound_is_rejected() {
        let h = harness(FakeThresholds::default());
        let error = h
            .thresholds
            .update("fake", "b1", Some("r1"), &bounds(json!({ "max": "hot" })))
            .await
            .unwrap_err();
        assert!(matches!(error, DomainError::Validation(_)));
        assert!(h.store.rows.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_temperature_limits_report_registered_rooms_even_when_they_have_no_bounds() {
        let h = harness(FakeThresholds {
            rows: std::sync::Mutex::new(vec![row(
                "b1",
                None,
                "temperature",
                json!({ "max": 25.0 }),
            )]),
            rooms: vec!["r1".to_owned(), "r2".to_owned()],
            refuse: false,
        });
        let view = h
            .thresholds
            .temperature_limits("b1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(view.max_temperature, Some(25.0));
        assert_eq!(view.rooms.len(), 2);
        assert_eq!(view.rooms[0].room_id, "r1");
        assert_eq!(view.rooms[0].max_temperature, None);
    }

    #[tokio::test]
    async fn the_temperature_limits_of_an_unregistered_building_are_absent() {
        let h = harness(FakeThresholds::default());
        assert!(
            h.thresholds
                .temperature_limits("b1")
                .await
                .unwrap()
                .is_none()
        );
    }
}
