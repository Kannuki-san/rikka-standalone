use rikka_net::HeaderMap;
use rikka_oauth::{Client, Loopback, Refresh, Token};
use serde::{Deserialize, Serialize};

use rikka_llm::{Error, Result};
use rikka_llm_adapter::{BrowserLogin, Credentials};

use crate::{hub, project};

const AUTHORIZE: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN: &str = "https://oauth2.googleapis.com/token";
const CLIENT_ID: &str = "1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleusercontent.com";
const CLIENT_SECRET: &str = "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";
const PORT: u16 = 51121;
const PATH: &str = "/oauth-callback";
const SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform \
https://www.googleapis.com/auth/userinfo.email \
https://www.googleapis.com/auth/userinfo.profile \
https://www.googleapis.com/auth/aicode \
https://www.googleapis.com/auth/cclog \
https://www.googleapis.com/auth/experimentsandconfigs";

#[derive(Clone, Serialize, Deserialize)]
pub struct AntigravityCredentials {
    #[serde(flatten)]
    token: Token,
    project_id: String,
}

impl AntigravityCredentials {
    #[must_use]
    pub(crate) fn email(&self) -> &str {
        self.token.identity().text(&["email"])
    }

    #[must_use]
    pub(crate) fn project_id(&self) -> &str {
        &self.project_id
    }
}

impl Refresh for AntigravityCredentials {
    type Error = rikka_llm::Error;

    fn expires_at(&self) -> Option<u64> {
        self.token.expires_at()
    }

    async fn refresh(&self) -> Result<AntigravityCredentials> {
        let refresh_token = self.token.refresh_token().ok_or(Error::Expired)?;
        let token = client()?
            .refresh(refresh_token)
            .send()
            .await?
            .fill_missing_from(&self.token);
        Ok(AntigravityCredentials {
            token,
            project_id: self.project_id.clone(),
        })
    }
}

impl Credentials for AntigravityCredentials {
    fn headers(&self) -> Result<HeaderMap> {
        Ok(rikka_oauth::bearer(self.token.access_token())?)
    }
}

pub(crate) fn login() -> BrowserLogin<AntigravityCredentials> {
    BrowserLogin::loopback(
        client,
        Loopback::localhost(PORT).path(PATH),
        AUTHORIZE,
        |request| {
            request
                .scope(SCOPE)
                .pkce()
                .param("access_type", "offline")
                .param("prompt", "consent")
        },
        |authorized| async move {
            let exchange = authorized
                .client
                .exchange(&authorized.callback, &authorized.authorization);
            let (token, ()) = tokio::join!(exchange.send(), hub::refresh());
            let token = token?;
            let project_id =
                project::of_account(authorized.client.http(), token.access_token()).await?;
            Ok(AntigravityCredentials { token, project_id })
        },
    )
}

fn client() -> Result<Client> {
    Ok(Client::builder(CLIENT_ID, TOKEN)
        .secret(CLIENT_SECRET)
        .build()?)
}

impl std::fmt::Debug for AntigravityCredentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AntigravityCredentials")
            .field("email", &self.email())
            .field("project_id", &self.project_id)
            .field("expires_at", &self.token.expires_at())
            .finish_non_exhaustive()
    }
}
