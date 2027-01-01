use rikka_llm::wire::{self, CloudCode, Transport, listing};
use rikka_llm::{Meter, Model, ModelInfo};
use rikka_llm_adapter::{Auth, Listing, Result};
use serde_json::json;

use crate::auth::AntigravityCredentials;
use crate::{BASE_URL, allowance, hub};

const GENERATE: &str = ":streamGenerateContent?alt=sse";
const MODELS: &str = ":fetchAvailableModels";
const QUOTA: &str = ":retrieveUserQuotaSummary";

pub(super) fn connect(auth: &Auth<'_, AntigravityCredentials>, model: &ModelInfo) -> Result<Model> {
    let project = auth.tokens()?.project_id().to_owned();
    Ok(CloudCode::new(transport(auth, GENERATE)?, model.clone(), project).build())
}

pub(super) fn listing(auth: &Auth<'_, AntigravityCredentials>) -> Result<Listing> {
    let project = auth.tokens()?.project_id().to_owned();
    let transport = transport(auth, MODELS)?;
    Ok(Listing::new(async move {
        hub::refresh().await;
        let current = wire::headers().user_agent(&hub::agent()).build()?;
        listing::cloud_code::models(&transport, &project, &current).await
    }))
}

pub(super) fn meter(auth: &Auth<'_, AntigravityCredentials>) -> Result<Meter> {
    let project = auth.tokens()?.project_id().to_owned();
    Ok(wire::posted_meter(
        transport(auth, QUOTA)?,
        json!({ "project": project }),
        allowance::read,
    ))
}

fn transport(auth: &Auth<'_, AntigravityCredentials>, path: &str) -> Result<Transport> {
    let headers = wire::headers().user_agent(&hub::agent()).json().build()?;
    auth.transport(wire::endpoint_under(BASE_URL, path)?, headers)
}
