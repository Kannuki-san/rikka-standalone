use rikka_sync::Mutex;
use std::fs::File;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use rikka_llm::wire::{self, Messages};
use rikka_llm::{Model, ModelInfo, Value, json};
use rikka_llm_adapter::{
    Access, Adapter, Auth, Credentials, DynAdapter, Result, Service, SharedTokens, SignInMethod,
    TokenStore, Unreadable,
};
use rikka_net::HeaderMap;
use rikka_oauth::Refresh;
use rikka_test_llm::{Reply, Server};
use serde::{Deserialize, Serialize};

const EXPIRED: u64 = 1;
const LASTING: u64 = u64::MAX / 2;

static RENEWALS: AtomicUsize = AtomicUsize::new(0);
static SIGNED_OUT_MEANWHILE: OnceLock<Arc<Kept>> = OnceLock::new();

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Tokens {
    refresh_token: String,
    expires_at: u64,
}

impl Refresh for Tokens {
    type Error = rikka_llm::Error;

    fn expires_at(&self) -> Option<u64> {
        Some(self.expires_at)
    }

    async fn refresh(&self) -> rikka_llm::Result<Tokens> {
        RENEWALS.fetch_add(1, Ordering::SeqCst);
        tokio::task::yield_now().await;
        if let Some(kept) = SIGNED_OUT_MEANWHILE.get() {
            *kept.tokens.lock() = None;
        }
        Ok(Tokens {
            refresh_token: format!("{}'", self.refresh_token),
            expires_at: LASTING,
        })
    }
}

impl Credentials for Tokens {
    fn headers(&self) -> rikka_llm::Result<HeaderMap> {
        wire::headers().bearer(&self.refresh_token).build()
    }
}

struct Signed {
    endpoint: String,
}

impl Adapter for Signed {
    type Tokens = Tokens;

    const SERVICE: Service<Tokens> = Service {
        id: "signed",
        label: "Signed",
        sign_in: SignInMethod::Key { variable: "SIGNED" },
    };

    fn connect(&self, auth: &Auth<'_, Tokens>, model: &ModelInfo) -> Result<Model> {
        let transport = auth.transport(wire::endpoint(&self.endpoint)?, HeaderMap::new())?;
        Ok(Messages::new(transport, model.id()).build())
    }
}

struct Kept {
    tokens: Mutex<Option<Value>>,
    saves: AtomicUsize,
}

impl Kept {
    fn holding(tokens: Option<Value>) -> Arc<Kept> {
        Arc::new(Kept {
            tokens: Mutex::new(tokens),
            saves: AtomicUsize::new(0),
        })
    }

    fn saves(&self) -> usize {
        self.saves.load(Ordering::SeqCst)
    }
}

impl TokenStore for Kept {
    fn lock(&self) -> BoxFuture<'_, Option<File>> {
        async { None }.boxed()
    }

    fn load(&self) -> BoxFuture<'_, std::result::Result<Option<Value>, Unreadable>> {
        async { Ok(self.tokens.lock().clone()) }.boxed()
    }

    fn save(&self, tokens: Value) -> BoxFuture<'_, ()> {
        async move {
            self.saves.fetch_add(1, Ordering::SeqCst);
            *self.tokens.lock() = Some(tokens);
        }
        .boxed()
    }
}

fn tokens(expires_at: u64) -> Value {
    json!({ "refresh_token": "first", "expires_at": expires_at })
}

const ANSWER: [&str; 3] = [
    r#"{"type":"message_start","message":{"id":"msg_1","model":"m","usage":{}}}"#,
    r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{}}"#,
    r#"{"type":"message_stop"}"#,
];

async fn answered(model: &Model) -> bool {
    match model.chat().user("hi").stream().await {
        Ok(stream) => stream.response().await.is_ok(),
        Err(_) => false,
    }
}

#[tokio::test]
async fn transports_of_one_account_renew_once() {
    let server = Server::streaming(&ANSWER);
    let adapter = Signed {
        endpoint: server.url().to_owned(),
    };
    let expired = tokens(EXPIRED);

    let kept = Kept::holding(Some(expired.clone()));
    let shared = Arc::new(SharedTokens::new(Arc::clone(&kept) as Arc<dyn TokenStore>));
    shared.hold(Some(expired.clone()));
    let connect = |shared: &Arc<SharedTokens>| {
        let access = Access::new(String::new(), Some(&expired), Some(Arc::clone(shared)));
        DynAdapter::connect(&adapter, &access, &ModelInfo::new("m", "M", 0, 0))
            .expect("the account is signed in")
    };
    let (one, other) = (connect(&shared), connect(&shared));

    let (first, second) = tokio::join!(answered(&one), answered(&other));
    assert!(first && second);
    assert_eq!(RENEWALS.load(Ordering::SeqCst), 1);
    assert_eq!(kept.saves(), 1);

    let renewed_elsewhere = Kept::holding(Some(tokens(LASTING)));
    let shared = Arc::new(SharedTokens::new(
        Arc::clone(&renewed_elsewhere) as Arc<dyn TokenStore>
    ));
    shared.hold(Some(expired.clone()));
    assert!(answered(&connect(&shared)).await);
    assert_eq!(RENEWALS.load(Ordering::SeqCst), 1);
    assert_eq!(renewed_elsewhere.saves(), 0);
}

fn lasting(refresh_token: &str) -> Value {
    json!({ "refresh_token": refresh_token, "expires_at": LASTING })
}

async fn asked(server: &Server, held: &str, kept: &Arc<Kept>) -> bool {
    let adapter = Signed {
        endpoint: server.url().to_owned(),
    };
    let held = lasting(held);
    let shared = Arc::new(SharedTokens::new(Arc::clone(kept) as Arc<dyn TokenStore>));
    shared.hold(Some(held.clone()));
    let access = Access::new(String::new(), Some(&held), Some(shared));
    let model = DynAdapter::connect(&adapter, &access, &ModelInfo::new("m", "M", 0, 0))
        .expect("the account is signed in");
    answered(&model).await
}

fn accepting_only_renewed() -> Server {
    Server::routed(|asked| match asked.header("authorization") {
        Some(signed) if signed.ends_with('\'') => Reply::events(&ANSWER),
        _ => Reply::json(
            401,
            &json!({ "Code": 401, "Error": "Invalid access token" }),
        ),
    })
}

#[tokio::test]
async fn refused_tokens_renew() {
    let cases = [
        ("held is stored", Some("first"), 2, Some("first'")),
        ("stored is refused too", Some("second"), 3, Some("second'")),
        ("renewed elsewhere", Some("second'"), 2, Some("second'")),
        ("signed out elsewhere", None, 1, None),
    ];
    for (case, stored, requests, left) in cases {
        let server = accepting_only_renewed();
        let kept = Kept::holding(stored.map(lasting));
        assert_eq!(
            asked(&server, "first", &kept).await,
            left.is_some(),
            "{case}"
        );
        assert_eq!(server.exchanges().len(), requests, "{case}");
        assert_eq!(*kept.tokens.lock(), left.map(lasting), "{case}");
    }
}

#[tokio::test]
async fn sign_out_during_renewal_stays_signed_out() {
    let kept = Kept::holding(Some(lasting("first")));
    assert!(SIGNED_OUT_MEANWHILE.set(Arc::clone(&kept)).is_ok());

    asked(&accepting_only_renewed(), "first", &kept).await;
    assert_eq!(RENEWALS.load(Ordering::SeqCst), 1);
    assert!(kept.tokens.lock().is_none());
    assert_eq!(kept.saves(), 0);
}
