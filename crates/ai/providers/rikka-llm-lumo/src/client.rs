use rikka_llm::wire::{self, Completions, CompletionsDialect, Transport, listing};
use rikka_llm::{Meter, Model};
use rikka_llm_adapter::{Auth, Listing, Result};

use crate::allowance;
use crate::encryption::Encryption;
use crate::session::LumoSession;

pub(crate) const APP_VERSION: &str = "web-lumo@2.1.2.4";

const CHAT: &str = "https://lumo.proton.me/api/ai/v1/chat/completions";
const MODELS: &str = "https://lumo.proton.me/api/ai/v1/models";
const LIMITS: &str = "https://lumo.proton.me/api/ai/v1/limits";

pub(super) fn connect(auth: &Auth<'_, LumoSession>, model: &str) -> Result<Model> {
    Ok(Completions::new(
        transport(auth, CHAT)?,
        model,
        CompletionsDialect::Compatible,
    )
    .legacy_max_tokens()
    .sealed(Encryption::to_lumo()?)
    .build())
}

pub(super) fn listing(auth: &Auth<'_, LumoSession>) -> Result<Listing> {
    let transport = transport(auth, MODELS)?;
    Ok(Listing::new(async move {
        listing::lumo::models(&transport).await
    }))
}

pub(super) fn meter(auth: &Auth<'_, LumoSession>) -> Result<Meter> {
    Ok(wire::meter(transport(auth, LIMITS)?, allowance::read))
}

fn transport(auth: &Auth<'_, LumoSession>, endpoint: &str) -> Result<Transport> {
    let headers = wire::headers()
        .set("x-pm-appversion", APP_VERSION)
        .build()?;
    auth.transport(wire::endpoint(endpoint)?, headers)
}
