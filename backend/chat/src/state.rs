use std::sync::Arc;

use crate::service::conversations::Conversations;

#[derive(Clone)]
pub struct AppState {
    pub conversations: Arc<Conversations>,
}
