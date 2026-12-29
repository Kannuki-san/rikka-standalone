use std::time::Duration;

use rikka_net::StatusCode;
use rikka_proton_account::{Account, ApiFailure, ForkKey, ForkedSession};
use rikka_proton_api::{Api, ApiBuilder, Environment, percent};

use rikka_llm::wire;
use rikka_llm::{Error, Result};
use rikka_llm_adapter::BrowserLogin;

use crate::client::APP_VERSION;
use crate::session::LumoSession;

const API: &str = "https://lumo.proton.me/api/";
const SIGN_IN: &str = "https://account.proton.me/desktop/login?app=lumo&pv=3";
const PENDING: StatusCode = StatusCode::UNPROCESSABLE_ENTITY;
const ASK_EVERY: Duration = Duration::from_secs(2);
const PATIENCE: Duration = Duration::from_secs(600);

/// A Proton sign-in waiting to be approved in the browser. Proton then hands over a session of
/// the Lumo web app; the account's password never reaches this process.
pub struct Invitation {
    account: Account,
    selector: String,
    url: String,
}

impl Invitation {
    pub async fn reserve(api: Api) -> Result<Invitation> {
        let client = api.app_version().client().to_owned();
        let account = Account::new(api);
        let reserved = account.fork_invitation().await.map_err(declined)?;
        let code = reserved.sign_in_code(&ForkKey::generate(), &client);
        Ok(Invitation {
            account,
            selector: reserved.selector,
            url: format!("{SIGN_IN}#payload={}", percent::encode(&code)),
        })
    }

    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    pub async fn accepted(self) -> Result<LumoSession> {
        let forked = tokio::time::timeout(PATIENCE, self.granted())
            .await
            .map_err(|_| Error::Timeout)??;

        let api = self.account.api();
        api.set_session(forked.session().session())
            .map_err(refused)?;
        let user = self.account.user().await.map_err(declined)?;
        let session = api.session().ok_or(Error::Expired)?;
        let who = user
            .email
            .filter(|email| !email.is_empty())
            .or(user.name)
            .unwrap_or_default();
        Ok(LumoSession::new(&session, who))
    }

    async fn granted(&self) -> Result<ForkedSession> {
        loop {
            let error = match self.account.forked_session(&self.selector).await {
                Ok(forked) => return Ok(forked),
                Err(error) => error,
            };
            let Some(pause) = pause_after(&error) else {
                return Err(declined(error));
            };
            tokio::time::sleep(pause).await;
        }
    }
}

impl std::fmt::Debug for Invitation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Invitation").finish_non_exhaustive()
    }
}

pub(crate) fn api() -> ApiBuilder {
    Api::builder()
        .environment(Environment::custom(API).expect("Lumo's address should parse"))
        .app_version(APP_VERSION)
}

pub(crate) fn login() -> BrowserLogin<LumoSession> {
    BrowserLogin::start(async {
        let invitation = Invitation::reserve(api().build().map_err(refused)?).await?;
        Ok((invitation.url().to_owned(), invitation.accepted()))
    })
}

pub(crate) fn refused(error: rikka_proton_api::Error) -> Error {
    match error {
        rikka_proton_api::Error::SessionExpired | rikka_proton_api::Error::MissingSession => {
            Error::Expired
        }
        rikka_proton_api::Error::Unauthorized => Error::Unauthorized,
        rikka_proton_api::Error::TooManyRequests { retry_after } => {
            Error::RateLimited { retry_after }
        }
        rikka_proton_api::Error::Network(error) => wire::translate(error),
        error if is_server_fault(&error) => Error::Overloaded,
        error => Error::Login(error.to_string()),
    }
}

fn declined(error: rikka_proton_account::Error) -> Error {
    match error {
        rikka_proton_account::Error::Api(error) => refused(error),
        error => Error::Login(error.to_string()),
    }
}

fn pause_after(error: &rikka_proton_account::Error) -> Option<Duration> {
    match error.api()? {
        rikka_proton_api::Error::TooManyRequests { retry_after } => {
            Some(retry_after.map_or(ASK_EVERY, |asked| asked.max(ASK_EVERY)))
        }
        error => {
            let passes =
                error.status() == Some(PENDING) || error.is_unreachable() || is_server_fault(error);
            passes.then_some(ASK_EVERY)
        }
    }
}

fn is_server_fault(error: &rikka_proton_api::Error) -> bool {
    error
        .status()
        .is_some_and(|status| status.is_server_error())
}
