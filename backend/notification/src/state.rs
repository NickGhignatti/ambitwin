use std::sync::Arc;

use crate::service::preferences::Preferences;

#[derive(Clone)]
pub struct AppState {
    pub preferences: Arc<Preferences>,
    pub vapid_public_key: String,
}
