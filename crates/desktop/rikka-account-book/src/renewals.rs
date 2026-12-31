use std::sync::Arc;

use rikka_sync::Mutex;
use serde::Serialize;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::vault::FolderSecret;

/// Saves a sign-in again whenever its service renews it.
///
/// Renewals can follow each other faster than the keyring takes them. Only the newest is saved
/// then, so an older one never ends up as what the next start reads.
#[derive(Clone)]
pub struct Renewals {
    secret: FolderSecret,
    label: &'static str,
    newest: Arc<Mutex<Option<Value>>>,
    saving: Arc<tokio::sync::Mutex<()>>,
}

impl Renewals {
    #[must_use]
    pub fn new(secret: FolderSecret, label: &'static str) -> Renewals {
        Renewals {
            secret,
            label,
            newest: Arc::default(),
            saving: Arc::default(),
        }
    }

    /// Takes `value` as the newest at once; the returned future saves the newest there is.
    pub fn save<T: Serialize>(
        &self,
        value: &T,
    ) -> impl Future<Output = Result<()>> + Send + use<T> {
        let taken = serde_json::to_value(value)
            .map(|value| *self.newest.lock() = Some(value))
            .map_err(Error::Value);
        let renewals = self.clone();
        async move {
            taken?;
            let _saving = renewals.saving.lock().await;
            let newest = renewals.newest.lock().take();
            match newest {
                Some(value) => renewals.secret.renew(renewals.label, &value).await,
                None => Ok(()),
            }
        }
    }
}

impl std::fmt::Debug for Renewals {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Renewals")
            .field("secret", &self.secret)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}
