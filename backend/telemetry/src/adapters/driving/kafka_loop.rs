use async_trait::async_trait;
use futures::StreamExt;
use rdkafka::ClientConfig;
use rdkafka::consumer::{CommitMode, Consumer, StreamConsumer};
use rdkafka::message::Message;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

const RECONNECT_DELAY: Duration = Duration::from_secs(5);

/// What became of one message: `Settled` is committed, `Retry` is read again.
#[derive(Debug, PartialEq)]
pub enum Disposition {
    Settled,
    Retry,
}

#[async_trait]
pub trait MessageHandler: Send + Sync {
    async fn handle(&self, payload: Option<&[u8]>) -> Disposition;
}

/// Reads `topic` with `config` forever, at least once: a message is committed only once
/// `handler` settles it. On `Retry` the consumer reconnects, which rewinds to the last commit.
pub fn spawn<Handler: MessageHandler + 'static>(
    topic: &'static str,
    mut config: ClientConfig,
    handler: Arc<Handler>,
) -> JoinHandle<()> {
    config.set("enable.auto.commit", "false");
    tokio::spawn(async move {
        loop {
            match consume(topic, &config, handler.as_ref()).await {
                Ok(()) => log::warn!("{topic} stream ended, reconnecting"),
                Err(error) => log::error!("{topic} consumer failed: {error}"),
            }
            tokio::time::sleep(RECONNECT_DELAY).await;
        }
    })
}

async fn consume(
    topic: &str,
    config: &ClientConfig,
    handler: &impl MessageHandler,
) -> anyhow::Result<()> {
    let consumer: StreamConsumer = config.create()?;
    consumer.subscribe(&[topic])?;

    let mut stream = consumer.stream();
    while let Some(message) = stream.next().await {
        let message = match message {
            Ok(message) => message,
            Err(error) => {
                log::error!("{topic} consumer error: {error}");
                continue;
            }
        };
        if handler.handle(message.payload()).await == Disposition::Retry {
            anyhow::bail!("{topic} offset {} unsettled, rereading", message.offset());
        }
        if let Err(error) = consumer.commit_message(&message, CommitMode::Async) {
            log::error!(
                "failed to commit {topic} offset {}: {error}",
                message.offset()
            );
        }
    }
    Ok(())
}
