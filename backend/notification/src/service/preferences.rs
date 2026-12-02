use std::sync::Arc;

use crate::domain::{AccountPreferences, DomainError, PreferenceUpdate, WebPushSubscription};
use crate::service::ports::{PreferenceStore, SubscriptionStore};

pub struct Preferences {
    subscriptions: Arc<dyn SubscriptionStore>,
    preferences: Arc<dyn PreferenceStore>,
}

impl Preferences {
    pub fn new(
        subscriptions: Arc<dyn SubscriptionStore>,
        preferences: Arc<dyn PreferenceStore>,
    ) -> Self {
        Preferences {
            subscriptions,
            preferences,
        }
    }

    pub async fn register_device(
        &self,
        subscription: &WebPushSubscription,
    ) -> Result<(), DomainError> {
        self.subscriptions
            .upsert(subscription)
            .await
            .map_err(DomainError::Internal)
    }

    pub async fn of_account(
        &self,
        account_name: &str,
    ) -> Result<Vec<AccountPreferences>, DomainError> {
        self.preferences
            .find_by_account(account_name)
            .await
            .map_err(DomainError::Internal)
    }

    pub async fn apply(&self, updates: &[PreferenceUpdate]) -> Result<(), DomainError> {
        for update in updates {
            self.preferences
                .set(update)
                .await
                .map_err(DomainError::Internal)?;
        }
        Ok(())
    }
}
