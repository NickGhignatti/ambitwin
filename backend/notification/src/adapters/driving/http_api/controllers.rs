use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::json;

use crate::domain::{Audience, DomainError, GatewayClaims, PreferenceRequest, WebPushSubscription};
use crate::state::AppState;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct IncomingKeys {
    pub p256dh: Option<String>,
    pub auth: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct IncomingSubscription {
    pub endpoint: Option<String>,
    pub keys: Option<IncomingKeys>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SubscribeRequest {
    #[serde(rename = "domainName")]
    pub domain_name: Option<String>,
    #[serde(rename = "domainId")]
    pub domain_id: Option<String>,
    pub subscription: Option<IncomingSubscription>,
    pub endpoint: Option<String>,
    pub keys: Option<IncomingKeys>,
    #[serde(flatten)]
    pub preferences: PreferenceRequest,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct UpdatePreferenceRequest {
    #[serde(rename = "domainName")]
    pub domain_name: Option<String>,
    #[serde(rename = "domainId")]
    pub domain_id: Option<String>,
    #[serde(flatten)]
    pub preferences: PreferenceRequest,
}

fn domain_of(domain_name: Option<String>, domain_id: Option<String>) -> Option<String> {
    domain_name.or(domain_id).filter(|name| !name.is_empty())
}

fn require_membership(claims: &GatewayClaims, domain_name: &str) -> Result<(), DomainError> {
    if Audience::of(claims).permits(domain_name) {
        return Ok(());
    }
    Err(DomainError::Forbidden(format!(
        "Not a member of domain {domain_name}"
    )))
}

pub async fn public_key(State(state): State<AppState>) -> impl IntoResponse {
    Json(json!({ "publicVapidKey": state.vapid_public_key }))
}

pub async fn subscribe(
    State(state): State<AppState>,
    claims: GatewayClaims,
    Json(body): Json<SubscribeRequest>,
) -> Result<impl IntoResponse, DomainError> {
    let account_name = claims.account_name();
    let supplied = match body.subscription {
        Some(subscription) if subscription.endpoint.is_some() => subscription,
        _ => IncomingSubscription {
            endpoint: body.endpoint,
            keys: body.keys,
        },
    };
    let keys = supplied.keys.unwrap_or_default();

    let subscription = WebPushSubscription::new(
        account_name,
        supplied.endpoint.as_deref(),
        keys.p256dh.as_deref(),
        keys.auth.as_deref(),
    )?;
    state.preferences.register_device(&subscription).await?;

    if let Some(domain_name) = domain_of(body.domain_name, body.domain_id) {
        require_membership(&claims, &domain_name)?;
        let updates = body
            .preferences
            .resolve_lenient(account_name, &domain_name)?;
        state.preferences.apply(&updates).await?;
    }

    Ok((StatusCode::CREATED, Json(json!({ "success": true }))))
}

pub async fn get_preferences(
    State(state): State<AppState>,
    claims: GatewayClaims,
) -> Result<impl IntoResponse, DomainError> {
    let account_preferences = state.preferences.of_account(claims.account_name()).await?;
    Ok(Json(
        json!({ "success": true, "accountPreferences": account_preferences }),
    ))
}

pub async fn update_preference(
    State(state): State<AppState>,
    claims: GatewayClaims,
    Json(body): Json<UpdatePreferenceRequest>,
) -> Result<impl IntoResponse, DomainError> {
    let account_name = claims.account_name();
    let domain_name = domain_of(body.domain_name, body.domain_id)
        .ok_or_else(|| DomainError::Validation("domainName is required".to_string()))?;
    require_membership(&claims, &domain_name)?;

    let updates = body
        .preferences
        .resolve_strict(account_name, &domain_name)?;
    state.preferences.apply(&updates).await?;

    Ok(Json(json!({ "success": true })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::Value;
    use tower::ServiceExt;

    use crate::adapters::ratelimit::RateLimiter;
    use crate::domain::CLAIMS_HEADER;
    use crate::service::fakes::{InMemoryPreferences, InMemorySubscriptions};
    use crate::service::preferences::Preferences;
    use crate::state::AppState;

    struct Harness {
        state: AppState,
        subscriptions: Arc<InMemorySubscriptions>,
        stored: Arc<InMemoryPreferences>,
    }

    fn harness() -> Harness {
        let subscriptions = Arc::new(InMemorySubscriptions::default());
        let stored = Arc::new(InMemoryPreferences::default());
        let preferences = Arc::new(Preferences::new(subscriptions.clone(), stored.clone()));

        Harness {
            state: AppState {
                preferences,
                vapid_public_key: "BPublicKey".to_string(),
                rate_limiter: RateLimiter::new(false),
            },
            subscriptions,
            stored,
        }
    }

    impl Harness {
        fn endpoints_of(&self, account: &str) -> Vec<String> {
            self.subscriptions
                .subscriptions
                .lock()
                .unwrap()
                .iter()
                .filter(|subscription| subscription.account_name == account)
                .map(|subscription| subscription.endpoint.clone())
                .collect()
        }

        async fn accounts(&self, domain: &str, notification_type: &str) -> Vec<String> {
            use crate::service::ports::PreferenceStore;
            self.stored
                .accounts_subscribed_to(domain, notification_type)
                .await
                .unwrap()
        }
    }

    fn claims_header(account: &str) -> String {
        claims_header_for(account, &["eng", "ops"])
    }

    fn claims_header_for(account: &str, domains: &[&str]) -> String {
        let memberships: Vec<String> = domains
            .iter()
            .map(|domain| format!(r#"{{"domain":"{domain}","role":"business_admin"}}"#))
            .collect();
        STANDARD.encode(format!(
            r#"{{"sub":"u1","accountName":"{account}","memberships":[{}]}}"#,
            memberships.join(",")
        ))
    }

    async fn call(state: &AppState, request: Request<Body>) -> (StatusCode, Value) {
        let response = crate::build_router(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, body)
    }

    fn post_with(uri: &str, header: Option<String>, body: Value) -> Request<Body> {
        let mut builder = Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json");
        if let Some(header) = header {
            builder = builder.header(CLAIMS_HEADER, header);
        }
        builder.body(Body::from(body.to_string())).unwrap()
    }

    fn post(uri: &str, account: Option<&str>, body: Value) -> Request<Body> {
        post_with(uri, account.map(claims_header), body)
    }

    fn get(uri: &str, account: Option<&str>) -> Request<Body> {
        let mut builder = Request::builder().method("GET").uri(uri);
        if let Some(account) = account {
            builder = builder.header(CLAIMS_HEADER, claims_header(account));
        }
        builder.body(Body::empty()).unwrap()
    }

    fn valid_subscription() -> Value {
        serde_json::json!({
            "endpoint": "https://fcm.googleapis.com/fcm/send/1",
            "keys": { "p256dh": "key", "auth": "auth" }
        })
    }

    #[tokio::test]
    async fn the_health_probe_needs_no_authentication() {
        let harness = harness();
        let (status, _) = call(&harness.state, get("/health", None)).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn the_public_key_is_served_without_authentication() {
        let harness = harness();
        let (status, body) = call(&harness.state, get("/public-key", None)).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["publicVapidKey"], "BPublicKey");
    }

    #[tokio::test]
    async fn every_other_route_rejects_a_request_without_claims() {
        let harness = harness();
        for request in [
            post("/subscribe", None, valid_subscription()),
            get("/preferences", None),
            post("/preferences", None, serde_json::json!({})),
        ] {
            let (status, _) = call(&harness.state, request).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
    }

    #[tokio::test]
    async fn subscribing_stores_the_device_against_the_authenticated_account() {
        let harness = harness();
        let (status, body) = call(
            &harness.state,
            post("/subscribe", Some("ada"), valid_subscription()),
        )
        .await;

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body["success"], true);
        assert_eq!(
            harness.endpoints_of("ada"),
            vec!["https://fcm.googleapis.com/fcm/send/1"]
        );
    }

    #[tokio::test]
    async fn a_body_account_name_never_overrides_the_authenticated_one() {
        let harness = harness();
        let mut body = valid_subscription();
        body["accountName"] = serde_json::json!("mallory");

        call(&harness.state, post("/subscribe", Some("ada"), body)).await;

        assert!(harness.endpoints_of("mallory").is_empty());
        assert_eq!(harness.endpoints_of("ada").len(), 1);
    }

    #[tokio::test]
    async fn a_nested_subscription_object_is_accepted() {
        let harness = harness();
        let body = serde_json::json!({ "subscription": valid_subscription() });

        let (status, _) = call(&harness.state, post("/subscribe", Some("ada"), body)).await;

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(harness.endpoints_of("ada").len(), 1);
    }

    #[tokio::test]
    async fn a_subscription_without_keys_is_a_validation_error() {
        let harness = harness();
        let body = serde_json::json!({ "endpoint": "https://fcm.googleapis.com/fcm/send/1" });

        let (status, body) = call(&harness.state, post("/subscribe", Some("ada"), body)).await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["message"], "Invalid push subscription payload");
        assert_eq!(body["type"], "Validation Error");
    }

    #[tokio::test]
    async fn subscribing_with_a_domain_switches_on_every_alertable_metric() {
        let harness = harness();
        let mut body = valid_subscription();
        body["domainName"] = serde_json::json!("eng");

        call(&harness.state, post("/subscribe", Some("ada"), body)).await;

        for metric in ["temperature", "co2", "people_count"] {
            assert_eq!(
                harness.accounts("eng", metric).await,
                vec!["ada".to_string()],
                "{metric}"
            );
        }
    }

    #[tokio::test]
    async fn subscribing_without_a_domain_records_no_preference() {
        let harness = harness();
        call(
            &harness.state,
            post("/subscribe", Some("ada"), valid_subscription()),
        )
        .await;

        assert!(harness.stored.records.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn reading_preferences_ignores_the_account_name_in_the_url() {
        let harness = harness();
        let mut body = valid_subscription();
        body["domainName"] = serde_json::json!("eng");
        call(&harness.state, post("/subscribe", Some("ada"), body)).await;

        let (status, body) = call(&harness.state, get("/preferences/mallory", Some("ada"))).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["accountPreferences"][0]["accountName"], "ada");
    }

    #[tokio::test]
    async fn updating_a_preference_without_a_domain_is_a_validation_error() {
        let harness = harness();
        let (status, body) = call(
            &harness.state,
            post(
                "/preferences",
                Some("ada"),
                serde_json::json!({ "enabled": true }),
            ),
        )
        .await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["message"], "domainName is required");
    }

    #[tokio::test]
    async fn updating_a_preference_without_an_enabled_flag_is_a_validation_error() {
        let harness = harness();
        let (status, body) = call(
            &harness.state,
            post(
                "/preferences",
                Some("ada"),
                serde_json::json!({ "domainName": "eng" }),
            ),
        )
        .await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["message"], "enabled is required");
    }

    #[tokio::test]
    async fn a_domain_id_is_accepted_in_place_of_a_domain_name() {
        let harness = harness();
        let (status, _) = call(
            &harness.state,
            post(
                "/preferences",
                Some("ada"),
                serde_json::json!({ "domainId": "eng", "type": "temperature", "enabled": true }),
            ),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            harness.accounts("eng", "temperature").await,
            vec!["ada".to_string()]
        );
    }

    #[tokio::test]
    async fn subscribing_to_a_domain_the_caller_is_not_a_member_of_is_forbidden() {
        let harness = harness();
        let mut body = valid_subscription();
        body["domainName"] = serde_json::json!("finance");

        let (status, response) = call(
            &harness.state,
            post_with("/subscribe", Some(claims_header_for("ada", &["eng"])), body),
        )
        .await;

        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(response["type"], "Forbidden Error");
        assert!(harness.stored.records.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_forbidden_domain_still_leaves_the_device_registered() {
        let harness = harness();
        let mut body = valid_subscription();
        body["domainName"] = serde_json::json!("finance");

        call(
            &harness.state,
            post_with("/subscribe", Some(claims_header_for("ada", &["eng"])), body),
        )
        .await;

        assert_eq!(harness.endpoints_of("ada").len(), 1);
    }

    #[tokio::test]
    async fn updating_a_preference_for_a_foreign_domain_is_forbidden() {
        let harness = harness();

        let (status, _) = call(
            &harness.state,
            post_with(
                "/preferences",
                Some(claims_header_for("ada", &["eng"])),
                serde_json::json!({ "domainName": "finance", "enabled": true }),
            ),
        )
        .await;

        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(harness.stored.records.lock().unwrap().is_empty());
    }

    fn admin_header(account: &str) -> String {
        STANDARD.encode(format!(
            r#"{{"sub":"3f2b","accountName":"{account}","memberships":[{{"domain":"eng","role":"admin"}}]}}"#
        ))
    }

    #[tokio::test]
    async fn a_global_admin_may_set_preferences_for_any_domain() {
        let harness = harness();

        let (status, _) = call(
            &harness.state,
            post_with(
                "/preferences",
                Some(admin_header("root")),
                serde_json::json!({ "domainName": "finance", "type": "temperature", "enabled": true }),
            ),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            harness.accounts("finance", "temperature").await,
            vec!["root".to_string()]
        );
    }

    const PREFERENCES_WIRE: &str =
        include_str!("../../../../../../schemas/fixtures/notification-preferences.json");

    fn preference_cases(group: &str) -> Vec<Value> {
        let wire: Value = serde_json::from_str(PREFERENCES_WIRE).unwrap();
        wire[group].as_array().unwrap().clone()
    }

    #[tokio::test]
    async fn every_preferences_request_the_fixture_accepts_is_applied() {
        for case in preference_cases("requests") {
            let harness = harness();
            let (status, body) = call(
                &harness.state,
                post("/preferences", Some("ada"), case["body"].clone()),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{}: {body}", case["name"]);
        }
    }

    #[tokio::test]
    async fn every_preferences_request_the_fixture_rejects_is_refused_with_its_reason() {
        for case in preference_cases("rejected") {
            let harness = harness();
            let (status, body) = call(
                &harness.state,
                post("/preferences", Some("ada"), case["body"].clone()),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{}", case["name"]);
            assert_eq!(body["message"], case["reason"], "{}", case["name"]);
        }
    }

    #[tokio::test]
    async fn an_undecodable_claims_header_is_unauthorized() {
        let harness = harness();
        let request = Request::builder()
            .method("GET")
            .uri("/preferences")
            .header(CLAIMS_HEADER, "!!!not base64!!!")
            .body(Body::empty())
            .unwrap();

        let (status, body) = call(&harness.state, request).await;

        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["message"], "Invalid authentication token");
    }
}
