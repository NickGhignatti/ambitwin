use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use telemetry_schema::AlertEvent;

use crate::domain::{
    COOLDOWN_SECONDS, Notification, Severity, breach_cooldown_key, breach_message,
    breach_push_title, notification,
};
use crate::service::ports::{Clock, Cooldown, DomainDirectory, NotificationBus};
use crate::service::push::Push;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreachOutcome {
    Invalid,
    Unsupported,
    Failed,
    Suppressed,
    Delivered,
    Unroutable,
}

impl BreachOutcome {
    pub fn label(self) -> &'static str {
        match self {
            BreachOutcome::Invalid => "invalid",
            BreachOutcome::Unsupported => "unsupported_metric",
            BreachOutcome::Failed => "failed",
            BreachOutcome::Suppressed => "suppressed",
            BreachOutcome::Delivered => "delivered",
            BreachOutcome::Unroutable => "unroutable",
        }
    }
}

pub struct Alerts {
    bus: Arc<dyn NotificationBus>,
    cooldown: Arc<dyn Cooldown>,
    domain_directory: Arc<dyn DomainDirectory>,
    push: Arc<Push>,
    clock: Arc<dyn Clock>,
    sent_count: AtomicU64,
}

impl Alerts {
    pub fn new(
        bus: Arc<dyn NotificationBus>,
        cooldown: Arc<dyn Cooldown>,
        domain_directory: Arc<dyn DomainDirectory>,
        push: Arc<Push>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Alerts {
            bus,
            cooldown,
            domain_directory,
            push,
            clock,
            sent_count: AtomicU64::new(0),
        }
    }

    pub async fn on_breach(&self, raw: &str) -> BreachOutcome {
        let alert: AlertEvent = match serde_json::from_str(raw) {
            Ok(alert) => alert,
            Err(e) => {
                log::error!("[Event] Failed to process alert: {e}");
                return BreachOutcome::Invalid;
            }
        };

        if !alert.is_alertable() {
            log::warn!(
                "[Event] No delivery path for a {} breach in building {}, dropping",
                alert.metric,
                alert.building_id
            );
            return BreachOutcome::Unsupported;
        }

        let key = breach_cooldown_key(&alert);
        match self.cooldown.is_active(&key).await {
            Ok(true) => return BreachOutcome::Suppressed,
            Ok(false) => {}
            Err(e) => {
                log::error!("[Event] Failed to read the alert cooldown: {e:?}");
                return BreachOutcome::Failed;
            }
        }

        let message = breach_message(&alert);
        let building = alert.building_id.as_str();
        let domains = match self.domain_directory.domains_for_building(building).await {
            Ok(domains) => unique_non_empty(&domains),
            Err(e) => {
                log::error!("[Event] Failed to resolve domains for building {building}: {e:?}");
                return BreachOutcome::Failed;
            }
        };

        let outcome = if domains.is_empty() {
            // A message with no domain would reach every tenant's browser, so it is dropped.
            log::error!(
                "[Event] {label} alert for building {building} belongs to no domain, dropped. Alert: {message}",
                label = alert.label
            );
            BreachOutcome::Unroutable
        } else {
            self.deliver(&domains, &alert, &message).await;
            BreachOutcome::Delivered
        };

        if let Err(e) = self.cooldown.start(&key, COOLDOWN_SECONDS).await {
            log::error!("[Event] Failed to arm the alert cooldown: {e:?}");
        }
        outcome
    }

    /// Publishes one bell message per domain and pushes it to that domain's subscribers of the metric.
    async fn deliver(&self, domains: &[String], alert: &AlertEvent, message: &str) {
        let title = breach_push_title(alert);
        for domain_name in domains {
            let now = self.clock.now_millis();
            // the counter keeps ids apart when several messages share a millisecond
            let id = format!("{now}-{}", self.sent_count.fetch_add(1, Ordering::Relaxed));
            let sent = Notification {
                metric: Some(alert.metric.clone()),
                ..notification(id, now, Severity::Danger, &title, message, domain_name)
            };
            self.publish(&sent).await;
            self.push.to_domain(&sent, domain_name, &alert.metric).await;
        }
    }

    async fn publish(&self, sent: &Notification) {
        if let Err(e) = self.bus.publish(sent).await {
            log::error!("Failed to publish a notification: {e:?}");
        }
    }
}

fn unique_non_empty(domains: &[String]) -> Vec<String> {
    let mut unique: Vec<String> = Vec::new();
    for domain in domains.iter().filter(|name| !name.is_empty()) {
        if !unique.contains(domain) {
            unique.push(domain.clone());
        }
    }
    unique
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        AccountPreferences, Preference, SubscriptionKeys, TEMPERATURE, WebPushSubscription,
    };
    use crate::service::fakes::{
        FrozenClock, InMemoryCooldown, InMemoryPreferences, InMemorySubscriptions, RecordingBus,
        RecordingSender, StubDirectory,
    };

    const NOW: i64 = 1_700_000_000_000;

    struct Fixture {
        alerts: Alerts,
        bus: Arc<RecordingBus>,
        cooldown: Arc<InMemoryCooldown>,
        directory: Arc<StubDirectory>,
        sender: Arc<RecordingSender>,
    }

    fn fixture(directory: StubDirectory) -> Fixture {
        fixture_at(directory, NOW)
    }

    fn fixture_at(directory: StubDirectory, now: i64) -> Fixture {
        let subscriptions = Arc::new(InMemorySubscriptions::default());
        let preferences = Arc::new(InMemoryPreferences::default());
        let sender = Arc::new(RecordingSender::default());
        let bus = Arc::new(RecordingBus::default());
        let cooldown = Arc::new(InMemoryCooldown::default());
        let directory = Arc::new(directory);

        *preferences.records.lock().unwrap() = vec![AccountPreferences {
            account_name: "ada".to_string(),
            domain_name: "domain-a".to_string(),
            preferences: vec![Preference {
                notification_type: TEMPERATURE.to_string(),
                is_subscribed: true,
            }],
            created_at: "1970-01-01T00:00:00.000Z".to_string(),
        }];
        subscriptions
            .subscriptions
            .lock()
            .unwrap()
            .push(WebPushSubscription {
                account_name: "ada".to_string(),
                endpoint: "https://push/ada".to_string(),
                keys: SubscriptionKeys {
                    p256dh: "p".to_string(),
                    auth: "a".to_string(),
                },
            });

        let push = Arc::new(Push::new(subscriptions, preferences, sender.clone()));
        Fixture {
            alerts: Alerts::new(
                bus.clone(),
                cooldown.clone(),
                directory.clone(),
                push,
                Arc::new(FrozenClock(now)),
            ),
            bus,
            cooldown,
            directory,
            sender,
        }
    }

    fn temperature() -> AlertEvent {
        AlertEvent {
            building_id: "b1".to_string(),
            room_id: "r1".to_string(),
            building_name: "HQ".to_string(),
            room_name: "Lab 1".to_string(),
            metric: "temperature".to_string(),
            value: 40.0,
            label: "Temperature".to_string(),
            unit: Some("°C".to_string()),
            direction: telemetry_schema::BoundDirection::Above,
            threshold: 25.0,
            ts_ms: 1_600_000_000_000,
        }
    }

    fn co2() -> AlertEvent {
        AlertEvent {
            metric: "co2".to_string(),
            value: 1200.0,
            label: "CO2".to_string(),
            unit: Some("ppm".to_string()),
            threshold: 1000.0,
            ..temperature()
        }
    }

    fn breach() -> String {
        serde_json::to_string(&temperature()).unwrap()
    }

    fn breach_of(metric: &str, value: f64) -> String {
        serde_json::to_string(&AlertEvent {
            metric: metric.to_string(),
            value,
            label: metric.to_string(),
            unit: None,
            ..temperature()
        })
        .unwrap()
    }

    fn published(fixture: &Fixture) -> Vec<Notification> {
        fixture.bus.published.lock().unwrap().clone()
    }

    const WIRE: &str = include_str!("../../../../schemas/fixtures/notification.json");

    fn wire_case(name: &str) -> serde_json::Value {
        let wire: serde_json::Value = serde_json::from_str(WIRE).unwrap();
        let cases = wire["cases"].as_array().unwrap();
        cases.iter().find(|case| case["name"] == name).unwrap()["body"].clone()
    }

    fn wire_breach() -> String {
        serde_json::to_string(&AlertEvent {
            building_id: "bldg-3f2b4c5d".to_string(),
            room_id: "room-lab-2".to_string(),
            building_name: "Innovation Hub".to_string(),
            room_name: "Lab 2".to_string(),
            metric: "temperature".to_string(),
            value: 31.4,
            label: "Temperature".to_string(),
            unit: Some("°C".to_string()),
            direction: telemetry_schema::BoundDirection::Above,
            threshold: 28.0,
            ts_ms: 1_757_251_200_000,
        })
        .unwrap()
    }

    #[tokio::test]
    async fn a_scoped_breach_publishes_the_wire_fixture_byte_for_byte() {
        let fixture = fixture_at(
            StubDirectory::returning("bldg-3f2b4c5d", &["eng"]),
            1_757_251_200_000,
        );

        fixture.alerts.on_breach(&wire_breach()).await;

        assert_eq!(
            serde_json::to_value(&published(&fixture)[0]).unwrap(),
            wire_case("temperature breach, scoped to its domain")
        );
    }

    #[tokio::test]
    async fn a_breach_publishes_a_domain_scoped_alert_and_pushes_to_its_subscribers() {
        let fixture = fixture(StubDirectory::returning("b1", &["domain-a"]));

        let outcome = fixture.alerts.on_breach(&breach()).await;

        assert_eq!(outcome, BreachOutcome::Delivered);
        let published = published(&fixture);
        assert_eq!(published.len(), 1);
        assert_eq!(
            published[0].message,
            "HQ : Lab 1 Temperature is 40 °C (above maximum)"
        );
        assert_eq!(published[0].r#type, Severity::Danger);
        assert_eq!(published[0].domain_name, "domain-a");
        assert_eq!(published[0].metric.as_deref(), Some("temperature"));
        assert_eq!(fixture.sender.endpoints(), vec!["https://push/ada"]);
        assert_eq!(fixture.sender.sent.lock().unwrap()[0].1, published[0]);
    }

    #[tokio::test]
    async fn a_metric_with_no_delivery_path_is_dropped_and_said_so() {
        let fixture = fixture(StubDirectory::returning("b1", &["domain-a"]));

        let outcome = fixture.alerts.on_breach(&breach_of("noise", 80.0)).await;

        assert_eq!(outcome, BreachOutcome::Unsupported);
        assert_eq!(outcome.label(), "unsupported_metric");
        assert!(published(&fixture).is_empty());
        assert!(fixture.sender.endpoints().is_empty());
        assert!(fixture.cooldown.started.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_air_quality_breach_is_delivered_in_its_own_words_to_its_own_subscribers() {
        let fixture = fixture(StubDirectory::returning("b1", &["domain-a"]));

        let outcome = fixture
            .alerts
            .on_breach(&serde_json::to_string(&co2()).unwrap())
            .await;

        assert_eq!(outcome, BreachOutcome::Delivered);
        let published = published(&fixture);
        assert_eq!(
            published[0].message,
            "HQ : Lab 1 CO2 is 1200 ppm (above maximum)"
        );
        assert_eq!(published[0].title, "CO2 Alert - HQ");
        assert_eq!(published[0].metric.as_deref(), Some("co2"));
        assert!(
            fixture.sender.endpoints().is_empty(),
            "ada opted into temperature only"
        );
    }

    #[tokio::test]
    async fn a_co2_cooldown_never_silences_a_temperature_breach_in_the_same_room() {
        let fixture = fixture(StubDirectory::returning("b1", &["domain-a"]));
        fixture
            .cooldown
            .active
            .lock()
            .unwrap()
            .push("alert:co2:b1:r1".to_string());

        let outcome = fixture.alerts.on_breach(&breach()).await;

        assert_eq!(outcome, BreachOutcome::Delivered);
    }

    #[tokio::test]
    async fn an_alert_that_is_not_the_shape_the_producer_writes_is_invalid() {
        let fixture = fixture(StubDirectory::returning("b1", &["domain-a"]));

        for raw in [
            "not json",
            r#"{"buildingId":"b1","roomId":"r1","type":"temperature"}"#,
            r#"{"roomId":"r1","temperature":40,"type":"temperature","direction":"high","threshold":25,"timestamp":1}"#,
        ] {
            assert_eq!(fixture.alerts.on_breach(raw).await, BreachOutcome::Invalid);
        }
        assert!(published(&fixture).is_empty());
        assert!(fixture.cooldown.started.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_breach_arms_a_five_minute_cooldown_keyed_by_building_and_room() {
        let fixture = fixture(StubDirectory::returning("b1", &["domain-a"]));

        fixture.alerts.on_breach(&breach()).await;

        assert_eq!(
            *fixture.cooldown.started.lock().unwrap(),
            vec![("alert:temperature:b1:r1".to_string(), 300)]
        );
    }

    #[tokio::test]
    async fn an_active_cooldown_suppresses_the_lookup_the_publish_and_the_rearm() {
        let fixture = fixture(StubDirectory::returning("b1", &["domain-a"]));
        fixture
            .cooldown
            .active
            .lock()
            .unwrap()
            .push("alert:temperature:b1:r1".to_string());

        let outcome = fixture.alerts.on_breach(&breach()).await;

        assert_eq!(outcome, BreachOutcome::Suppressed);
        assert!(fixture.directory.calls.lock().unwrap().is_empty());
        assert!(published(&fixture).is_empty());
        assert!(fixture.cooldown.started.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_failed_lookup_is_failed_publishes_nothing_and_leaves_the_cooldown_unarmed() {
        let fixture = fixture(StubDirectory::failing());

        let outcome = fixture.alerts.on_breach(&breach()).await;

        assert_eq!(outcome, BreachOutcome::Failed);
        assert!(published(&fixture).is_empty());
        assert!(fixture.sender.sent.lock().unwrap().is_empty());
        assert!(fixture.cooldown.started.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_building_in_no_domain_is_unroutable_publishes_nothing_but_arms_the_cooldown() {
        let fixture = fixture(StubDirectory::empty());

        let outcome = fixture.alerts.on_breach(&breach()).await;

        assert_eq!(outcome, BreachOutcome::Unroutable);
        assert!(published(&fixture).is_empty());
        assert_eq!(fixture.cooldown.started.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn the_listener_survives_a_malformed_message_and_handles_the_next_one() {
        let fixture = fixture(StubDirectory::returning("b1", &["domain-a"]));

        fixture.alerts.on_breach("not-json").await;
        fixture.alerts.on_breach(&breach()).await;

        assert_eq!(published(&fixture).len(), 1);
    }

    #[tokio::test]
    async fn duplicate_and_blank_domains_are_delivered_once() {
        let fixture = fixture(StubDirectory::returning(
            "b1",
            &["", "domain-a", "domain-a"],
        ));

        fixture.alerts.on_breach(&breach()).await;

        let published = published(&fixture);
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].domain_name, "domain-a");
    }

    #[tokio::test]
    async fn messages_built_in_the_same_millisecond_get_different_ids() {
        let fixture = fixture(StubDirectory::returning("b1", &["domain-a", "domain-b"]));

        fixture.alerts.on_breach(&breach()).await;

        let published = published(&fixture);
        assert_eq!(published.len(), 2);
        assert_ne!(published[0].id, published[1].id);
    }
}
