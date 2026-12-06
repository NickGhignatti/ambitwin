use dashmap::DashMap;
use mongodb::Collection;
use std::sync::Arc;

use crate::infra::twin::TwinDirectory;
use crate::models::PreferenceDocument;

#[derive(Clone)]
pub struct AppState {
    pub building_preferences: Arc<DashMap<String, Vec<String>>>,
    pub building_cards: Arc<DashMap<String, Vec<String>>>,
    pub mongo_col: Collection<PreferenceDocument>,
    pub twin: TwinDirectory,
}

impl AppState {
    pub fn new(mongo_col: Collection<PreferenceDocument>, twin_url: String) -> Self {
        Self {
            building_preferences: Arc::new(DashMap::new()),
            building_cards: Arc::new(DashMap::new()),
            mongo_col,
            twin: TwinDirectory::new(twin_url),
        }
    }
}
