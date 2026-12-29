mod allowance;
mod answer;
mod cipher;
mod client;
mod encryption;
mod request;
mod session;
mod sign_in;

use rikka_llm::{Meter, Model, ModelInfo};
use rikka_llm_adapter::{Adapter, Auth, Listing, Result, Service, SignInMethod};

pub use encryption::Encryption;
pub use session::LumoSession;
pub use sign_in::Invitation;

#[derive(Debug)]
pub struct LumoAdapter;

impl Adapter for LumoAdapter {
    type Tokens = LumoSession;

    const SERVICE: Service<LumoSession> = Service {
        id: "lumo",
        label: "Lumo",
        sign_in: SignInMethod::Browser(sign_in::login),
    };

    fn who(&self, tokens: &LumoSession) -> String {
        tokens.email().to_owned()
    }

    fn connect(&self, auth: &Auth<'_, LumoSession>, model: &ModelInfo) -> Result<Model> {
        client::connect(auth, model.id())
    }

    fn meter(&self, auth: &Auth<'_, LumoSession>) -> Option<Result<Meter>> {
        Some(client::meter(auth))
    }

    fn listing(&self, auth: &Auth<'_, LumoSession>) -> Option<Result<Listing>> {
        Some(client::listing(auth))
    }
}
