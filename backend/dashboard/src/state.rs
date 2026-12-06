use dashmap::DashMap;
use mongodb::Collection;
use std::sync::Arc;

use crate::infra::twin::TwinDirectory;
use crate::models::PreferenceDocument;

#[derive(Clone)]
pub struct AppState {
    pub building_columns: Arc<DashMap<String, Vec<String>>>,
    pub building_cards: Arc<DashMap<String, Vec<String>>>,
    pub preferences_collection: Collection<PreferenceDocument>,
    pub twin: TwinDirectory,
}

impl AppState {
    pub fn new(preferences_collection: Collection<PreferenceDocument>, twin_url: String) -> Self {
        Self {
            building_columns: Arc::new(DashMap::new()),
            building_cards: Arc::new(DashMap::new()),
            preferences_collection,
            twin: TwinDirectory::new(twin_url),
        }
    }
}
