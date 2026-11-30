use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::core::auth::CLAIMS_HEADER;

const TTL: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(2);
const RETRY_BACKOFF: Duration = Duration::from_millis(50);
const RETRY_JITTER_MS: u64 = 50;

/// Building id and the caller's claims: digital-twin answers only with the caller's own domains.
type LookupKey = (String, String);
/// Filled once by the first caller; everyone asking meanwhile awaits the same answer.
type Lookup = Arc<tokio::sync::OnceCell<(Instant, Vec<String>)>>;

pub struct BuildingDomains {
    base_url: String,
    client: reqwest::Client,
    lookups: Mutex<HashMap<LookupKey, Lookup>>,
}

/// Spreads a fleet's retries instead of having every pod come back at the same
/// instant. Taken from the clock rather than a `rand` dependency: this needs to
/// be uneven, not unpredictable.
fn backoff() -> Duration {
    let jitter = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| u64::from(since.subsec_nanos()) % RETRY_JITTER_MS)
        .unwrap_or(0);
    RETRY_BACKOFF + Duration::from_millis(jitter)
}

fn is_fresh(lookup: &Lookup) -> bool {
    lookup
        .get()
        .is_some_and(|(fetched_at, _)| fetched_at.elapsed() < TTL)
}

impl BuildingDomains {
    pub fn new(base_url: String) -> Self {
        Self {
            base_url,
            client: reqwest::Client::builder()
                .timeout(TIMEOUT)
                .build()
                .expect("an HTTP client with a timeout is constructible"),
            lookups: Mutex::new(HashMap::new()),
        }
    }

    /// Forgets expired answers every `TTL`, so ids nobody asks again do not pile up.
    pub async fn forget_expired_forever(self: Arc<Self>) {
        loop {
            tokio::time::sleep(TTL).await;
            self.forget_expired();
        }
    }

    fn forget_expired(&self) {
        // an unanswered lookup either failed or is in flight; its waiters keep their own Arc
        self.lookups
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, lookup| is_fresh(lookup));
    }

    /// One lookup per building and caller at a time. A subscribe storm after a deploy is
    /// exactly when digital-twin is slowest, and without this every socket in
    /// that storm asks it the same question separately.
    fn lookup(&self, key: LookupKey) -> Lookup {
        let mut lookups = self.lookups.lock().unwrap_or_else(|e| e.into_inner());
        let lookup = lookups.entry(key).or_default();
        if lookup.initialized() && !is_fresh(lookup) {
            *lookup = Lookup::default();
        }
        lookup.clone()
    }

    fn url(&self, building_id: &str) -> Option<reqwest::Url> {
        let mut url = reqwest::Url::parse(&self.base_url).ok()?;
        url.path_segments_mut()
            .ok()?
            .push("domain")
            .push(building_id);
        Some(url)
    }

    pub async fn of(&self, building_id: &str, claims: &str) -> Option<Vec<String>> {
        let lookup = self.lookup((building_id.to_owned(), claims.to_owned()));
        let (_, domains) = lookup
            .get_or_try_init(|| async {
                let domains = self.fetch(building_id, claims).await.ok_or(())?;
                Ok::<_, ()>((Instant::now(), domains))
            })
            .await
            .ok()?;
        Some(domains.clone())
    }

    async fn fetch(&self, building_id: &str, claims: &str) -> Option<Vec<String>> {
        // One retry, because a GET is safe to repeat and a dropped connection
        // should not cost a subscriber its dashboard. Transport failures and
        // 5xx only: a 404 means the building is not there, and asking again
        // will not change that.
        let mut attempts = 0;
        let response = loop {
            let outcome = self
                .client
                .get(self.url(building_id)?)
                .header(CLAIMS_HEADER, claims)
                .send()
                .await;

            let worth_retrying = match &outcome {
                Err(_) => true,
                Ok(response) => response.status().is_server_error(),
            };
            if worth_retrying && attempts == 0 {
                attempts += 1;
                tokio::time::sleep(backoff()).await;
                continue;
            }
            break outcome
                .inspect_err(|error| {
                    log::warn!("digital-twin unreachable for {building_id}: {error}")
                })
                .ok()?;
        };

        if !response.status().is_success() {
            log::warn!(
                "digital-twin answered {} for {building_id}",
                response.status()
            );
            return None;
        }

        let domains: Vec<String> = response
            .json()
            .await
            .inspect_err(|error| log::warn!("digital-twin sent no domain list: {error}"))
            .ok()?;

        Some(domains)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory() -> BuildingDomains {
        BuildingDomains::new("http://digital-twin:3000".to_string())
    }

    #[test]
    fn the_lookup_url_is_the_domain_route_of_the_building() {
        assert_eq!(
            directory().url("b1").unwrap().as_str(),
            "http://digital-twin:3000/domain/b1"
        );
    }

    #[test]
    fn a_building_id_with_a_slash_cannot_escape_the_domain_route() {
        assert_eq!(
            directory().url("../buildings").unwrap().as_str(),
            "http://digital-twin:3000/domain/..%2Fbuildings"
        );
    }

    #[test]
    fn a_building_id_keeps_the_colons_that_belong_to_it() {
        assert_eq!(
            directory().url("site:b1").unwrap().as_str(),
            "http://digital-twin:3000/domain/site:b1"
        );
    }

    fn key(building_id: &str) -> LookupKey {
        (building_id.to_string(), "claims".to_string())
    }

    fn answered_at(fetched_at: Instant) -> Lookup {
        Arc::new(tokio::sync::OnceCell::new_with(Some((fetched_at, vec![]))))
    }

    fn expired() -> Instant {
        Instant::now() - TTL
    }

    #[test]
    fn expired_and_unanswered_lookups_are_forgotten() {
        let directory = directory();
        directory.lookups.lock().unwrap().extend([
            (key("expired"), answered_at(expired())),
            (key("unanswered"), Lookup::default()),
            (key("fresh"), answered_at(Instant::now())),
        ]);

        directory.forget_expired();

        let left: Vec<_> = directory.lookups.lock().unwrap().keys().cloned().collect();
        assert_eq!(left, [key("fresh")]);
    }

    #[tokio::test]
    async fn a_fresh_answer_is_reused_and_an_expired_one_is_asked_again() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::path("/domain/unknown"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json([""; 0]))
            .mount(&server)
            .await;
        let directory = BuildingDomains::new(server.uri());

        directory.of("unknown", "claims").await;
        directory.of("unknown", "claims").await;
        assert_eq!(server.received_requests().await.unwrap().len(), 1);

        directory
            .lookups
            .lock()
            .unwrap()
            .insert(key("unknown"), answered_at(expired()));
        assert_eq!(directory.of("unknown", "claims").await, Some(vec![]));
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_server_error_is_retried_once_and_then_succeeds() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/domain/b1"))
            .respond_with(wiremock::ResponseTemplate::new(503))
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&server)
            .await;
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/domain/b1"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(["acme"]))
            .with_priority(2)
            .mount(&server)
            .await;

        let domains = BuildingDomains::new(server.uri()).of("b1", "claims").await;

        assert_eq!(domains, Some(vec!["acme".to_string()]));
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_missing_building_is_not_retried() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/domain/b1"))
            .respond_with(wiremock::ResponseTemplate::new(404))
            .mount(&server)
            .await;

        assert_eq!(
            BuildingDomains::new(server.uri()).of("b1", "claims").await,
            None
        );
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn one_callers_answer_is_never_reused_for_another_caller() {
        let server = wiremock::MockServer::start().await;
        for (claims, domains) in [("eve", vec![]), ("alice", vec!["acme"])] {
            wiremock::Mock::given(wiremock::matchers::path("/domain/b1"))
                .and(wiremock::matchers::header(CLAIMS_HEADER, claims))
                .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(domains))
                .mount(&server)
                .await;
        }
        let directory = BuildingDomains::new(server.uri());

        assert_eq!(directory.of("b1", "eve").await, Some(vec![]));
        assert_eq!(
            directory.of("b1", "alice").await,
            Some(vec!["acme".to_string()])
        );
    }

    #[tokio::test]
    async fn concurrent_subscribers_to_one_building_make_a_single_request() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/domain/b1"))
            .respond_with(
                wiremock::ResponseTemplate::new(200)
                    .set_body_json(["acme"])
                    .set_delay(Duration::from_millis(300)),
            )
            .mount(&server)
            .await;

        let directory = Arc::new(BuildingDomains::new(server.uri()));
        let lookups: Vec<_> = (0..5)
            .map(|_| {
                let directory = directory.clone();
                tokio::spawn(async move { directory.of("b1", "claims").await })
            })
            .collect();

        for lookup in lookups {
            assert_eq!(lookup.await.unwrap(), Some(vec!["acme".to_string()]));
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}
