use std::sync::Arc;
use std::time::Instant;

use socketioxide::SocketIo;
use socketioxide::extract::{AckSender, Data, Extension, SocketRef, State};

use crate::core::auth::{CLAIMS_HEADER, Identity, authenticate_claims_header, may_read_building};
use crate::core::relay::Delivery;
use crate::core::rooms::{room_for_building, room_for_domain};
use crate::core::subscription::{SubscriptionOutcome, ack};
use crate::shell::metrics::{
    CONNECTED_CLIENTS, CONNECTIONS_REJECTED_TOTAL, SUBSCRIPTIONS_REJECTED_TOTAL,
};
use crate::shell::twin::BuildingDomains;

#[derive(Debug, Clone)]
pub struct ClaimsHeader(pub String);

#[derive(Debug, Clone, Copy)]
pub struct ConnectedAt(pub Instant);

pub async fn authenticate(socket: SocketRef) -> Result<(), &'static str> {
    let header = socket
        .req_parts()
        .headers
        .get(CLAIMS_HEADER)
        .and_then(|value| value.to_str().ok());

    let Some((header, identity)) = header.zip(authenticate_claims_header(header)) else {
        CONNECTIONS_REJECTED_TOTAL.inc();
        return Err("unauthorized");
    };

    socket.extensions.insert(ClaimsHeader(header.to_owned()));
    socket.extensions.insert(identity);
    Ok(())
}

pub async fn on_connect(socket: SocketRef, Extension(identity): Extension<Identity>) {
    CONNECTED_CLIENTS.inc();
    socket.extensions.insert(ConnectedAt(Instant::now()));

    for domain in &identity.domains {
        socket.join(room_for_domain(domain));
    }

    socket.on("subscribe_building", subscribe_building);
    socket.on("unsubscribe_building", unsubscribe_building);
    socket.on_disconnect(on_disconnect);
}

async fn subscribe_building(
    socket: SocketRef,
    Extension(identity): Extension<Identity>,
    Extension(ClaimsHeader(claims)): Extension<ClaimsHeader>,
    State(directory): State<Arc<BuildingDomains>>,
    Data(building_id): Data<String>,
    acknowledge: AckSender,
) {
    let outcome = match directory.domains_of(&building_id, &claims).await {
        None => SubscriptionOutcome::LookupFailed,
        Some(domains) if !may_read_building(&identity, &domains) => SubscriptionOutcome::Forbidden,
        Some(_) => {
            socket.join(room_for_building(&building_id));
            SubscriptionOutcome::Joined
        }
    };

    if let Some(reason) = outcome.reason() {
        SUBSCRIPTIONS_REJECTED_TOTAL
            .with_label_values(&[reason])
            .inc();
    }

    let _ = acknowledge.send(&ack(&building_id, outcome));
}

async fn unsubscribe_building(socket: SocketRef, Data(building_id): Data<String>) {
    socket.leave(room_for_building(&building_id));
}

async fn on_disconnect() {
    CONNECTED_CLIENTS.dec();
}

pub async fn deliver(io: &SocketIo, event: &'static str, delivery: Delivery) {
    if let Err(error) = io.to(delivery.room).emit(event, &delivery.payload).await {
        log::warn!("failed to emit {event}: {error}");
    }
}
