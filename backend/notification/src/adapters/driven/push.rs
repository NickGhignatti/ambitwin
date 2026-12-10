use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use std::time::Duration;
use web_push_native::jwt_simple::algorithms::ES256KeyPair;
use web_push_native::p256::PublicKey;
use web_push_native::{Auth, WebPushBuilder};

use crate::domain::{Notification, WebPushSubscription};
use crate::service::ports::{PushOutcome, PushSender};

const SUBJECT: &str = "mailto:admin@kubeet.dev";
const TIMEOUT: Duration = Duration::from_secs(10);

pub struct WebPushSender {
    vapid_key: Option<ES256KeyPair>,
    client: reqwest::Client,
}

impl WebPushSender {
    pub fn new(public_key: &str, private_key: &str) -> Self {
        Self::with_timeout(public_key, private_key, TIMEOUT)
    }

    fn with_timeout(public_key: &str, private_key: &str, timeout: Duration) -> Self {
        let vapid_key = (!public_key.is_empty() && !private_key.is_empty())
            .then(|| ES256KeyPair::from_bytes(&decode(private_key)?))
            .transpose()
            .unwrap_or_else(|e| {
                log::error!("VAPID private key is not a valid base64url EC key: {e}");
                None
            });
        if vapid_key.is_none() {
            log::error!("VAPID keys are not configured; push notifications are disabled");
        }
        WebPushSender {
            vapid_key,
            client: reqwest::Client::builder()
                .timeout(timeout)
                .build()
                .expect("an HTTP client with a timeout is constructible"),
        }
    }

    fn encrypt(
        &self,
        subscription: &WebPushSubscription,
        body: &[u8],
    ) -> anyhow::Result<http::Request<Vec<u8>>> {
        let vapid_key = self
            .vapid_key
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("VAPID keys are not configured"))?;
        let browser_key = PublicKey::from_sec1_bytes(&decode(&subscription.keys.p256dh)?)?;
        let auth: Auth = decode(&subscription.keys.auth)?
            .try_into()
            .map_err(|_| anyhow::anyhow!("push auth secret is not 16 bytes"))?;

        Ok(
            WebPushBuilder::new(subscription.endpoint.parse()?, browser_key, auth)
                .with_vapid(vapid_key, SUBJECT)
                .build(body)?,
        )
    }

    async fn post(&self, request: http::Request<Vec<u8>>) -> anyhow::Result<u16> {
        Ok(self
            .client
            .execute(request.try_into()?)
            .await?
            .status()
            .as_u16())
    }
}

// browsers send base64url keys unpadded, older clients padded
fn decode(text: &str) -> anyhow::Result<Vec<u8>> {
    Ok(URL_SAFE_NO_PAD.decode(text.trim_end_matches('='))?)
}

#[async_trait]
impl PushSender for WebPushSender {
    async fn send(
        &self,
        subscription: &WebPushSubscription,
        payload: &Notification,
    ) -> PushOutcome {
        let status = async {
            let body = serde_json::to_vec(payload)?;
            self.post(self.encrypt(subscription, &body)?).await
        };

        match status.await {
            // 403 is a rejected VAPID signature, not a dead device: deleting on it would drop every subscription.
            Ok(404 | 410) => PushOutcome::SubscriptionGone,
            Ok(status) if (200..300).contains(&status) => PushOutcome::Delivered,
            Ok(status) => {
                log::error!("Push failed: {status}");
                PushOutcome::Failed
            }
            Err(e) => {
                log::error!("Push failed: {e}");
                PushOutcome::Failed
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::SubscriptionKeys;
    use web_push_native::p256::SecretKey;
    use wiremock::matchers::{header, method};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const PRIVATE_KEY: &str = "IQ9Ur0ykXoHS9gzfYX0aBjy9lvdrjx_PFUXmie9YRcY";
    const PUBLIC_KEY: &str =
        "BMjQIp55pdbU8pfCBKyXcZjlmER_mXt5LqNrN1hrXbdBS5EnhIbMu3Au-RV53iIpztzNXkGI56BFB1udQ8Bq_H4";
    // RFC 8291 section 5 browser keys, so a test can decrypt what the sender wrote
    const BROWSER_PRIVATE_KEY: &str = "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94";
    const BROWSER_PUBLIC_KEY: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const BROWSER_AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

    fn subscription(endpoint: String) -> WebPushSubscription {
        WebPushSubscription {
            account_name: "ada".to_string(),
            endpoint,
            keys: SubscriptionKeys {
                p256dh: BROWSER_PUBLIC_KEY.to_string(),
                auth: BROWSER_AUTH.to_string(),
            },
        }
    }

    fn sample() -> crate::domain::Notification {
        crate::domain::notification(
            "n1".into(),
            0,
            crate::domain::Severity::Info,
            "t",
            "m",
            "d1",
        )
    }

    async fn outcome_for(status: u16) -> PushOutcome {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(header("content-encoding", "aes128gcm"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;

        WebPushSender::new(PUBLIC_KEY, PRIVATE_KEY)
            .send(&subscription(format!("{}/push/1", server.uri())), &sample())
            .await
    }

    #[tokio::test]
    async fn a_201_is_a_delivery() {
        assert_eq!(outcome_for(201).await, PushOutcome::Delivered);
    }

    #[tokio::test]
    async fn a_410_means_the_subscription_is_gone() {
        assert_eq!(outcome_for(410).await, PushOutcome::SubscriptionGone);
    }

    #[tokio::test]
    async fn a_404_means_the_subscription_is_gone() {
        assert_eq!(outcome_for(404).await, PushOutcome::SubscriptionGone);
    }

    #[tokio::test]
    async fn any_other_error_status_is_a_plain_failure() {
        assert_eq!(outcome_for(403).await, PushOutcome::Failed);
        assert_eq!(outcome_for(500).await, PushOutcome::Failed);
        assert_eq!(outcome_for(401).await, PushOutcome::Failed);
        assert_eq!(outcome_for(429).await, PushOutcome::Failed);
    }

    #[tokio::test]
    async fn an_endpoint_that_never_answers_fails_at_the_timeout() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(201).set_delay(Duration::from_secs(30)))
            .mount(&server)
            .await;

        let started = std::time::Instant::now();
        let outcome =
            WebPushSender::with_timeout(PUBLIC_KEY, PRIVATE_KEY, Duration::from_millis(200))
                .send(&subscription(format!("{}/push/1", server.uri())), &sample())
                .await;

        assert_eq!(outcome, PushOutcome::Failed);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_browser_decrypts_the_payload_and_the_request_names_the_vapid_key() {
        let request = WebPushSender::new(PUBLIC_KEY, PRIVATE_KEY)
            .encrypt(
                &subscription("https://push.example/1".to_string()),
                br#"{"title":"t"}"#,
            )
            .unwrap();

        let authorization = request.headers()["authorization"].to_str().unwrap();
        assert!(authorization.starts_with("vapid t="));
        assert!(authorization.ends_with(&format!("k={PUBLIC_KEY}")));

        let browser_secret =
            SecretKey::from_slice(&URL_SAFE_NO_PAD.decode(BROWSER_PRIVATE_KEY).unwrap()).unwrap();
        let auth = URL_SAFE_NO_PAD
            .decode(BROWSER_AUTH)
            .unwrap()
            .try_into()
            .unwrap();
        let body = web_push_native::decrypt(request.into_body(), &browser_secret, &auth).unwrap();
        assert_eq!(body, br#"{"title":"t"}"#);
    }

    #[tokio::test]
    async fn missing_vapid_keys_fail_every_send_instead_of_panicking() {
        let outcome = WebPushSender::new("", "")
            .send(
                &subscription("https://push.example/1".to_string()),
                &sample(),
            )
            .await;
        assert_eq!(outcome, PushOutcome::Failed);
    }
}
