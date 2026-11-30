use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::routing::get;
use futures_util::{Stream, StreamExt};
use prometheus::IntCounter;
use socketioxide::SocketIo;
use socketioxide::handler::ConnectHandler;
use tokio::net::TcpListener;
use tower_http::cors::CorsLayer;

use crate::core::relay::{
    Delivery, get_devices_delivery_plan, get_notification_delivery_plan,
    get_telemetry_delivery_plan,
};
use crate::core::session::{lifetime_for, sweep_interval};
use crate::shell::handlers::{ConnectedAt, authenticate, deliver, on_connect};
use crate::shell::metrics::{
    self, CHANNEL_DEVICES, CHANNEL_NOTIFICATIONS, CHANNEL_TELEMETRY, DEVICES_RELAYED_TOTAL,
    NOTIFICATIONS_RELAYED_TOTAL, RELAY_MESSAGES_SKIPPED_TOTAL, RELAY_PAYLOAD_BYTES_TOTAL,
    SOCKETS_EXPIRED_TOTAL, TELEMETRY_RELAYED_TOTAL, gather,
};
use crate::shell::twin::BuildingDomains;

pub const PORT: u16 = 3000;
const DEFAULT_FRONTEND_URL: &str = "http://localhost:5173";
const DEFAULT_TWIN_URL: &str = "http://digital-twin:3000";
const DEFAULT_MAX_LIFETIME: Duration = Duration::from_secs(15 * 60);
const RECONNECT_DELAY: Duration = Duration::from_secs(1);

pub fn redis_url() -> String {
    std::env::var("REDIS_URL").expect("REDIS_URL is set")
}

pub fn twin_url() -> String {
    std::env::var("DIGITAL_TWIN_URL").unwrap_or_else(|_| DEFAULT_TWIN_URL.to_string())
}

pub fn max_socket_lifetime() -> Duration {
    std::env::var("SOCKET_MAX_LIFETIME_SECS")
        .ok()
        .and_then(|value| value.parse().ok())
        .map(Duration::from_secs)
        .unwrap_or(DEFAULT_MAX_LIFETIME)
}

fn frontend_url() -> String {
    std::env::var("FRONTEND_URL").unwrap_or_else(|_| DEFAULT_FRONTEND_URL.to_string())
}

pub async fn serve<F>(
    listener: TcpListener,
    redis_url: String,
    twin_url: String,
    max_lifetime: Duration,
    shutdown: F,
) -> std::io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    metrics::init();

    let directory = Arc::new(BuildingDomains::new(twin_url));
    tokio::spawn(directory.clone().forget_expired_forever());

    let (layer, io) = SocketIo::builder().with_state(directory).build_layer();
    io.ns("/", on_connect.with(authenticate));

    tokio::spawn(subscribe_to_redis(io.clone(), redis_url));
    tokio::spawn(expire_stale_sockets(io, max_lifetime));

    let app = Router::new()
        .route("/health", get(async || StatusCode::OK))
        .route("/metrics", get(metrics))
        .layer(layer)
        .layer(cors());

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
}

async fn metrics() -> ([(header::HeaderName, &'static str); 1], String) {
    ([(header::CONTENT_TYPE, prometheus::TEXT_FORMAT)], gather())
}

fn cors() -> CorsLayer {
    let origin = frontend_url()
        .parse::<HeaderValue>()
        .expect("FRONTEND_URL is a valid origin header");

    CorsLayer::new()
        .allow_origin(origin)
        .allow_methods([Method::GET, Method::POST])
        .allow_credentials(true)
}

async fn expire_stale_sockets(io: SocketIo, max_lifetime: Duration) {
    let interval = sweep_interval(max_lifetime);

    loop {
        tokio::time::sleep(interval).await;

        for socket in io.sockets() {
            let Some(ConnectedAt(connected_at)) = socket.extensions.get::<ConnectedAt>() else {
                continue;
            };
            if connected_at.elapsed() < lifetime_for(&socket.id.to_string(), max_lifetime) {
                continue;
            }

            let id = socket.id;
            match socket.disconnect() {
                Ok(()) => SOCKETS_EXPIRED_TOTAL.inc(),
                Err(error) => log::warn!("failed to drop expired socket {id}: {error}"),
            }
        }
    }
}

async fn subscribe_to_redis(io: SocketIo, url: String) {
    loop {
        match connect_pubsub(&url).await {
            Ok(mut pubsub) => {
                consume(&io, pubsub.on_message()).await;
                log::warn!("Redis subscription ended, reconnecting");
            }
            Err(error) => log::error!("Redis Client Error {error}"),
        }

        tokio::time::sleep(RECONNECT_DELAY).await;
    }
}

async fn consume(io: &SocketIo, mut messages: impl Stream<Item = redis::Msg> + Unpin) {
    while let Some(message) = messages.next().await {
        // not text: an empty payload fails every plan, so it counts as skipped
        let payload = message.get_payload::<String>().unwrap_or_default();
        let (event, label, relayed, delivery) = route(message.get_channel_name(), &payload);

        let Some(delivery) = delivery else {
            RELAY_MESSAGES_SKIPPED_TOTAL
                .with_label_values(&[label])
                .inc();
            continue;
        };
        deliver(io, event, delivery).await;
        relayed.inc();
        RELAY_PAYLOAD_BYTES_TOTAL
            .with_label_values(&[label])
            .inc_by(payload.len() as u64);
    }
}

/// Picks the event name, metric label, relay counter and delivery plan for one Redis message.
fn route(
    channel: &str,
    payload: &str,
) -> (
    &'static str,
    &'static str,
    &'static IntCounter,
    Option<Delivery>,
) {
    if channel == notification_schema::NOTIFICATIONS_CHANNEL {
        let delivery = get_notification_delivery_plan(payload);
        (
            "notification",
            CHANNEL_NOTIFICATIONS,
            &NOTIFICATIONS_RELAYED_TOTAL,
            delivery,
        )
    } else if channel.starts_with(twin_schema::DEVICES_CHANNEL_PREFIX) {
        let delivery = get_devices_delivery_plan(channel, payload);
        ("devices", CHANNEL_DEVICES, &DEVICES_RELAYED_TOTAL, delivery)
    } else {
        let delivery = get_telemetry_delivery_plan(channel, payload);
        (
            "telemetry",
            CHANNEL_TELEMETRY,
            &TELEMETRY_RELAYED_TOTAL,
            delivery,
        )
    }
}

async fn connect_pubsub(url: &str) -> redis::RedisResult<redis::aio::PubSub> {
    let mut pubsub = redis::Client::open(url)?.get_async_pubsub().await?;
    pubsub
        .subscribe(notification_schema::NOTIFICATIONS_CHANNEL)
        .await?;
    pubsub
        .psubscribe(telemetry_schema::FILTERED_CHANNEL_PATTERN)
        .await?;
    pubsub
        .psubscribe(twin_schema::DEVICES_CHANNEL_PATTERN)
        .await?;
    Ok(pubsub)
}
