use rikka_sync::Mutex;
use std::fs::File;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use rikka_llm::wire::{Authorize, Call, Transport};
use rikka_llm::{Error, Result};
use rikka_net::{HeaderMap, Url};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

const RENEWAL_MARGIN: Duration = Duration::from_secs(300);

pub trait Credentials: rikka_oauth::Refresh<Error = rikka_llm::Error> + std::fmt::Debug {
    fn headers(&self) -> Result<HeaderMap>;
}

/// The store cannot be read now, so what it holds is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("stored credentials cannot be read")]
pub struct Unreadable;

pub trait TokenStore: Send + Sync + 'static {
    fn lock(&self) -> BoxFuture<'_, Option<File>>;

    /// The account's tokens, or `None` once it is signed out.
    fn load(&self) -> BoxFuture<'_, Result<Option<Value>, Unreadable>>;

    fn save(&self, tokens: Value) -> BoxFuture<'_, ()>;
}

pub struct SharedTokens {
    held: Mutex<Option<Value>>,
    renewing: futures_util::lock::Mutex<()>,
    store: Option<Arc<dyn TokenStore>>,
}

impl SharedTokens {
    #[must_use]
    pub fn new(store: Arc<dyn TokenStore>) -> SharedTokens {
        SharedTokens {
            held: Mutex::default(),
            renewing: futures_util::lock::Mutex::new(()),
            store: Some(store),
        }
    }

    pub(crate) fn private(tokens: Value) -> SharedTokens {
        SharedTokens {
            held: Mutex::new(Some(tokens)),
            renewing: futures_util::lock::Mutex::new(()),
            store: None,
        }
    }

    pub fn hold(&self, tokens: Option<Value>) {
        *self.held.lock() = tokens;
    }

    pub(crate) fn offer(&self, tokens: Value) {
        self.held.lock().get_or_insert(tokens);
    }

    fn exchange(&self, seen: Option<&Value>, tokens: &Value) {
        let mut held = self.held.lock();
        if held.as_ref() == seen {
            *held = Some(tokens.clone());
        }
    }
}

impl std::fmt::Debug for SharedTokens {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SharedTokens")
            .field("stored", &self.store.is_some())
            .finish_non_exhaustive()
    }
}

pub(crate) fn renewing<T>(
    endpoint: Url,
    headers: HeaderMap,
    shared: Arc<SharedTokens>,
) -> Result<Transport>
where
    T: Credentials + Serialize + DeserializeOwned,
{
    let signing: Signing<T> = Signing {
        shared,
        credentials: PhantomData,
    };
    Transport::authorized(endpoint, headers, Arc::new(signing))
}

struct Signing<T> {
    shared: Arc<SharedTokens>,
    credentials: PhantomData<fn() -> T>,
}

struct Reading<T> {
    tokens: T,
    written: Value,
}

impl<T: Credentials + DeserializeOwned> Reading<T> {
    fn of(written: Value) -> Option<Reading<T>> {
        let tokens = T::deserialize(&written).ok()?;
        Some(Reading { tokens, written })
    }

    fn signature(&self, refused: Option<&HeaderMap>) -> Result<Option<HeaderMap>> {
        if is_expired(&self.tokens) {
            return Ok(None);
        }
        let headers = self.tokens.headers()?;
        Ok((refused != Some(&headers)).then_some(headers))
    }
}

impl<T: Credentials + Serialize + DeserializeOwned> Signing<T> {
    async fn signed(&self, refused: Option<&HeaderMap>) -> Result<HeaderMap> {
        if let Some(held) = self.held()
            && let Some(headers) = held.signature(refused)?
        {
            return Ok(headers);
        }

        let _renewing = self.shared.renewing.lock().await;
        let held = self.held();
        if let Some(held) = &held
            && let Some(headers) = held.signature(refused)?
        {
            return Ok(headers);
        }

        let _locked = match &self.shared.store {
            Some(store) => store.lock().await,
            None => None,
        };
        let current = match self.stored().await {
            Ok(stored) => {
                let stored = stored.and_then(Reading::of).ok_or(Error::Expired)?;
                let seen = held.as_ref().map(|held| &held.written);
                self.shared.exchange(seen, &stored.written);
                stored
            }
            Err(Unreadable) => held.ok_or(Error::Expired)?,
        };
        if let Some(headers) = current.signature(refused)? {
            return Ok(headers);
        }

        let renewed = current.tokens.refresh().await?;
        let written = serde_json::to_value(&renewed).expect("credentials should serialize to JSON");
        let replaced = self
            .stored()
            .await
            .is_ok_and(|stored| stored.as_ref() != Some(&current.written));
        if let Some(store) = &self.shared.store
            && !replaced
        {
            store.save(written.clone()).await;
        }
        self.shared.exchange(Some(&current.written), &written);
        renewed.headers()
    }

    async fn stored(&self) -> Result<Option<Value>, Unreadable> {
        match &self.shared.store {
            Some(store) => store.load().await,
            None => Err(Unreadable),
        }
    }

    fn held(&self) -> Option<Reading<T>> {
        let written = self.shared.held.lock().clone()?;
        Reading::of(written)
    }
}

fn is_expired(tokens: &impl rikka_oauth::Refresh) -> bool {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    tokens
        .expires_at()
        .is_some_and(|expires_at| now + RENEWAL_MARGIN.as_secs() >= expires_at)
}

impl<T> std::fmt::Debug for Signing<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Signing")
            .field("shared", &self.shared)
            .finish()
    }
}

impl<T: Credentials + Serialize + DeserializeOwned> Authorize for Signing<T> {
    fn headers<'a>(&'a self, refused: Option<&'a HeaderMap>) -> Call<'a, HeaderMap> {
        Box::pin(self.signed(refused))
    }
}
