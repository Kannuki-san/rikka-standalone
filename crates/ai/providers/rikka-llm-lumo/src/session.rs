use rikka_net::HeaderMap;
use rikka_oauth::Refresh;
use rikka_proton_api::Session;
use serde::{Deserialize, Serialize};

use rikka_llm::Result;
use rikka_llm::wire;
use rikka_llm_adapter::Credentials;

use crate::sign_in;

#[derive(Clone, Serialize, Deserialize)]
pub struct LumoSession {
    uid: String,
    access_token: String,
    refresh_token: String,
    email: String,
}

impl LumoSession {
    pub(crate) fn new(session: &Session, email: String) -> LumoSession {
        LumoSession {
            uid: session.uid().to_owned(),
            access_token: session.access_token().to_owned(),
            refresh_token: session.refresh_token().to_owned(),
            email,
        }
    }

    #[must_use]
    pub fn email(&self) -> &str {
        &self.email
    }
}

impl Refresh for LumoSession {
    type Error = rikka_llm::Error;

    fn expires_at(&self) -> Option<u64> {
        None
    }

    async fn refresh(&self) -> Result<LumoSession> {
        let api = sign_in::api()
            .session(Session::new(
                &self.uid,
                &self.access_token,
                &self.refresh_token,
            ))
            .build()
            .map_err(sign_in::refused)?;
        let renewed = api.refresh().await.map_err(sign_in::refused)?;
        Ok(LumoSession::new(&renewed, self.email.clone()))
    }
}

impl Credentials for LumoSession {
    fn headers(&self) -> Result<HeaderMap> {
        wire::headers()
            .secret("x-pm-uid", &self.uid, "the session id")
            .bearer(&self.access_token)
            .build()
    }
}

impl std::fmt::Debug for LumoSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LumoSession")
            .field("email", &self.email)
            .finish_non_exhaustive()
    }
}
