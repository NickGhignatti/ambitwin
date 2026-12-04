use serde::{Deserialize, Serialize};

use crate::domain::error::DomainError;

pub const TEMPERATURE: &str = "temperature";
pub const NOTIFICATION_TYPES: &[&str] = telemetry_schema::ALERTABLE_METRICS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preference {
    #[serde(rename = "notificationType")]
    pub notification_type: String,
    #[serde(rename = "isSubscribed")]
    pub is_subscribed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountPreferences {
    #[serde(rename = "accountName")]
    pub account_name: String,
    #[serde(rename = "domainName")]
    pub domain_name: String,
    #[serde(default)]
    pub preferences: Vec<Preference>,
    #[serde(rename = "createdAt")]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreferenceUpdate {
    pub account_name: String,
    pub domain_name: String,
    pub notification_type: String,
    pub enabled: bool,
}

impl PreferenceUpdate {
    pub fn new(
        account_name: &str,
        domain_name: &str,
        notification_type: Option<&str>,
        enabled: bool,
    ) -> Result<Self, DomainError> {
        if account_name.trim().is_empty() {
            return Err(DomainError::Validation(
                "Invalid authenticated account".to_string(),
            ));
        }
        if domain_name.is_empty() {
            return Err(DomainError::Validation(
                "domainName is required".to_string(),
            ));
        }
        let notification_type = notification_type
            .filter(|named| !named.is_empty())
            .unwrap_or(TEMPERATURE);
        if !NOTIFICATION_TYPES.contains(&notification_type) {
            return Err(DomainError::Validation(format!(
                "type must be one of: {}",
                NOTIFICATION_TYPES.join(", ")
            )));
        }
        Ok(PreferenceUpdate {
            account_name: account_name.to_string(),
            domain_name: domain_name.to_string(),
            notification_type: notification_type.to_string(),
            enabled,
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct PreferenceEntry {
    #[serde(rename = "type")]
    pub notification_type: Option<String>,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PreferenceRequest {
    pub preferences: Option<Vec<PreferenceEntry>>,
    pub types: Option<Vec<String>>,
    pub enabled: Option<bool>,
    #[serde(rename = "type")]
    pub notification_type: Option<String>,
}

impl PreferenceRequest {
    fn explicit(
        &self,
        account_name: &str,
        domain_name: &str,
    ) -> Option<Result<Vec<PreferenceUpdate>, DomainError>> {
        let entries = self
            .preferences
            .as_ref()
            .filter(|entries| !entries.is_empty())?;
        Some(
            entries
                .iter()
                .map(|entry| {
                    PreferenceUpdate::new(
                        account_name,
                        domain_name,
                        entry.notification_type.as_deref(),
                        entry.enabled,
                    )
                })
                .collect(),
        )
    }

    /// The metrics the request names: `types` if given, else the single `type`.
    fn named_types(&self) -> Option<Vec<&str>> {
        if let Some(listed) = self.types.as_ref().filter(|types| !types.is_empty()) {
            return Some(listed.iter().map(String::as_str).collect());
        }

        let single = self
            .notification_type
            .as_deref()
            .filter(|named| !named.is_empty())?;
        Some(vec![single])
    }

    /// `/subscribe` rules: no type named means every alertable metric; `enabled` is on unless sent `false`.
    pub fn resolve_lenient(
        &self,
        account_name: &str,
        domain_name: &str,
    ) -> Result<Vec<PreferenceUpdate>, DomainError> {
        if let Some(updates) = self.explicit(account_name, domain_name) {
            return updates;
        }
        let enabled = self.enabled != Some(false);
        let types = self
            .named_types()
            .unwrap_or_else(|| NOTIFICATION_TYPES.to_vec());
        types
            .into_iter()
            .map(|notification_type| {
                PreferenceUpdate::new(account_name, domain_name, Some(notification_type), enabled)
            })
            .collect()
    }

    /// `POST /preferences` rules: `enabled` and a type (one, a list, or per entry) are required.
    pub fn resolve_strict(
        &self,
        account_name: &str,
        domain_name: &str,
    ) -> Result<Vec<PreferenceUpdate>, DomainError> {
        let unnamed =
            |entry: &PreferenceEntry| entry.notification_type.as_deref().is_none_or(str::is_empty);
        if self.preferences.iter().flatten().any(unnamed) {
            return Err(parameter_is_required("type"));
        }
        if let Some(updates) = self.explicit(account_name, domain_name) {
            return updates;
        }
        let enabled = self
            .enabled
            .ok_or_else(|| parameter_is_required("enabled"))?;
        let types = self
            .named_types()
            .ok_or_else(|| parameter_is_required("type"))?;
        types
            .into_iter()
            .map(|notification_type| {
                PreferenceUpdate::new(account_name, domain_name, Some(notification_type), enabled)
            })
            .collect()
    }
}

fn parameter_is_required(name: &str) -> DomainError {
    DomainError::Validation(format!("{name} is required"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(json: serde_json::Value) -> PreferenceRequest {
        serde_json::from_value(json).unwrap()
    }

    fn pairs(updates: Vec<PreferenceUpdate>) -> Vec<(String, bool)> {
        updates
            .into_iter()
            .map(|update| (update.notification_type, update.enabled))
            .collect()
    }

    fn update(
        account: &str,
        domain: &str,
        notification_type: Option<&str>,
    ) -> Result<PreferenceUpdate, DomainError> {
        PreferenceUpdate::new(account, domain, notification_type, true)
    }

    #[test]
    fn an_absent_notification_type_defaults_to_temperature() {
        assert_eq!(
            update("ada", "d1", None).unwrap().notification_type,
            TEMPERATURE
        );
    }

    #[test]
    fn an_empty_notification_type_defaults_to_temperature() {
        assert_eq!(
            update("ada", "d1", Some("")).unwrap().notification_type,
            TEMPERATURE
        );
    }

    #[test]
    fn a_known_notification_type_is_kept() {
        assert_eq!(
            update("ada", "d1", Some(TEMPERATURE))
                .unwrap()
                .notification_type,
            TEMPERATURE
        );
    }

    fn every_type(enabled: bool) -> Vec<(String, bool)> {
        NOTIFICATION_TYPES
            .iter()
            .map(|notification_type| (notification_type.to_string(), enabled))
            .collect()
    }

    #[test]
    fn a_type_without_a_delivery_path_is_rejected() {
        assert!(matches!(
            update("ada", "d1", Some("noise")),
            Err(DomainError::Validation(m))
                if m == "type must be one of: temperature, people_count, co2, indoor_aqi, humidity"
        ));
    }

    #[test]
    fn every_alertable_metric_is_a_type() {
        for metric in ["co2", "people_count"] {
            assert_eq!(
                update("ada", "d1", Some(metric)).unwrap().notification_type,
                metric
            );
        }
    }

    #[test]
    fn a_blank_account_is_rejected() {
        assert!(matches!(
            update("   ", "d1", None),
            Err(DomainError::Validation(_))
        ));
    }

    #[test]
    fn a_missing_domain_is_rejected() {
        assert!(matches!(
            update("ada", "", None),
            Err(DomainError::Validation(_))
        ));
    }

    #[test]
    fn an_explicit_preferences_array_wins_over_types_and_enabled() {
        let request = request(serde_json::json!({
            "preferences": [{ "type": "temperature", "enabled": false }],
            "types": ["temperature"],
            "enabled": true,
        }));

        let expected = vec![("temperature".to_string(), false)];
        assert_eq!(
            pairs(request.resolve_lenient("ada", "d1").unwrap()),
            expected
        );
        assert_eq!(
            pairs(request.resolve_strict("ada", "d1").unwrap()),
            expected
        );
    }

    #[test]
    fn a_types_array_applies_the_shared_enabled_flag() {
        let request = request(serde_json::json!({ "types": [TEMPERATURE], "enabled": false }));
        assert_eq!(
            pairs(request.resolve_strict("ada", "d1").unwrap()),
            vec![(TEMPERATURE.to_string(), false)]
        );
    }

    #[test]
    fn subscribe_treats_an_absent_enabled_as_on() {
        let request = request(serde_json::json!({ "types": [TEMPERATURE] }));
        assert_eq!(
            pairs(request.resolve_lenient("ada", "d1").unwrap()),
            vec![(TEMPERATURE.to_string(), true)]
        );
    }

    #[test]
    fn subscribe_honours_an_explicit_enabled_false() {
        let request = request(serde_json::json!({ "enabled": false }));
        assert_eq!(
            pairs(request.resolve_lenient("ada", "d1").unwrap()),
            every_type(false)
        );
    }

    #[test]
    fn subscribe_without_a_type_switches_on_every_alertable_metric() {
        let request = request(serde_json::json!({}));
        assert_eq!(
            pairs(request.resolve_lenient("ada", "d1").unwrap()),
            every_type(true)
        );
    }

    #[test]
    fn updating_preferences_requires_an_explicit_enabled_alongside_types() {
        let request = request(serde_json::json!({ "types": [TEMPERATURE] }));
        assert!(matches!(
            request.resolve_strict("ada", "d1"),
            Err(DomainError::Validation(m)) if m == "enabled is required"
        ));
    }

    #[test]
    fn updating_a_single_preference_requires_an_explicit_enabled() {
        let request = request(serde_json::json!({ "type": "a" }));
        assert!(matches!(
            request.resolve_strict("ada", "d1"),
            Err(DomainError::Validation(m)) if m == "enabled is required"
        ));
    }

    #[test]
    fn updating_a_single_preference_requires_a_type() {
        let request = request(serde_json::json!({ "enabled": true }));
        assert!(matches!(
            request.resolve_strict("ada", "d1"),
            Err(DomainError::Validation(m)) if m == "type is required"
        ));
    }

    #[test]
    fn an_empty_preferences_array_falls_through_to_the_other_forms() {
        let request = request(
            serde_json::json!({ "preferences": [], "type": "temperature", "enabled": true }),
        );
        assert_eq!(
            pairs(request.resolve_strict("ada", "d1").unwrap()),
            vec![(TEMPERATURE.to_string(), true)]
        );
    }

    #[test]
    fn preferences_serialise_with_the_field_names_the_frontend_reads() {
        let payload = serde_json::to_value(AccountPreferences {
            account_name: "ada".into(),
            domain_name: "d1".into(),
            preferences: vec![Preference {
                notification_type: TEMPERATURE.into(),
                is_subscribed: true,
            }],
            created_at: "2023-11-14T22:13:20.000Z".into(),
        })
        .unwrap();

        assert_eq!(payload["domainName"], "d1");
        assert_eq!(payload["preferences"][0]["notificationType"], "temperature");
        assert_eq!(payload["preferences"][0]["isSubscribed"], true);
    }

    #[test]
    fn an_update_entry_must_name_its_type_but_subscribe_defaults_it() {
        let request = request(serde_json::json!({ "preferences": [{ "enabled": true }] }));
        assert!(matches!(
            request.resolve_strict("ada", "d1"),
            Err(DomainError::Validation(m)) if m == "type is required"
        ));
        assert_eq!(
            pairs(request.resolve_lenient("ada", "d1").unwrap()),
            vec![(TEMPERATURE.to_string(), true)]
        );
    }

    #[test]
    fn subscribe_also_refuses_a_type_without_a_delivery_path() {
        let request = request(serde_json::json!({ "types": ["noise"] }));
        assert!(matches!(
            request.resolve_lenient("ada", "d1"),
            Err(DomainError::Validation(m))
                if m == "type must be one of: temperature, people_count, co2, indoor_aqi, humidity"
        ));
    }

    #[test]
    fn subscribe_with_a_single_type_switches_on_only_that_type() {
        let request = request(serde_json::json!({ "type": "co2" }));
        assert_eq!(
            pairs(request.resolve_lenient("ada", "d1").unwrap()),
            vec![("co2".to_string(), true)]
        );
    }

    #[test]
    fn subscribe_refuses_a_single_type_without_a_delivery_path() {
        let request = request(serde_json::json!({ "type": "noise" }));
        assert!(matches!(
            request.resolve_lenient("ada", "d1"),
            Err(DomainError::Validation(_))
        ));
    }

    const WIRE: &str = include_str!("../../../../schemas/fixtures/notification-preferences.json");

    #[test]
    fn the_fixture_reply_round_trips_byte_for_byte() {
        let wire: serde_json::Value = serde_json::from_str(WIRE).unwrap();
        let record = wire["response"]["accountPreferences"][0].clone();
        let parsed: AccountPreferences = serde_json::from_value(record.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), record);
    }
}
