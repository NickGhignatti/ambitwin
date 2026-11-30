use std::time::Duration;

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// `socket --health`: the exit code for the container healthcheck, or `None` to serve.
/// The image has no shell or curl, so the binary probes its own `/health`.
pub async fn probe_exit_code(port: u16) -> Option<i32> {
    if !std::env::args()
        .skip(1)
        .any(|argument| argument == "--health")
    {
        return None;
    }
    let response = match reqwest::Client::builder().timeout(PROBE_TIMEOUT).build() {
        Ok(client) => client
            .get(format!("http://127.0.0.1:{port}/health"))
            .send()
            .await
            .ok(),
        Err(_) => None,
    };
    Some(
        if response.is_some_and(|response| response.status().is_success()) {
            0
        } else {
            1
        },
    )
}
