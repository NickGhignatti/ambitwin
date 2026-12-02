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
        Ok(self.subscriptions.upsert(subscription).await?)
    }

    pub async fn of_account(
        &self,
        account_name: &str,
    ) -> Result<Vec<AccountPreferences>, DomainError> {
        Ok(self.preferences.find_by_account(account_name).await?)
    }

    pub async fn apply(&self, updates: &[PreferenceUpdate]) -> Result<(), DomainError> {
        for update in updates {
            self.preferences.set(update).await?;
        }
        Ok(())
    }
}
