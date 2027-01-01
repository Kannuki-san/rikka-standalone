use std::time::Duration;

use rikka_llm::wire::{self, text_of};
use rikka_llm::{Error, Result};
use rikka_net::{Client, RequestBuilder, header};
use serde_json::{Value, json};

use crate::{BASE_URL, hub};

const LOAD: &str = ":loadCodeAssist";
const ONBOARD: &str = ":onboardUser";
const OPERATION_PREFIX: &str = "v1internal/";
const OPERATION_CHECKS: usize = 30;
const OPERATION_INTERVAL: Duration = Duration::from_secs(1);

const IDE_TYPE: &str = "ANTIGRAVITY";
const FREE_TIER: &str = "free-tier";

pub(crate) async fn of_account(http: &Client, access_token: &str) -> Result<String> {
    let account = asked(
        http.post(wire::endpoint_under(BASE_URL, LOAD)?)
            .json(&json!({
                "metadata": { "ideType": IDE_TYPE },
                "mode": "FULL_ELIGIBILITY_CHECK",
            })),
        access_token,
    )
    .await?;
    if let Some(project) = named(&account) {
        return Ok(project);
    }
    match ineligibility(&account) {
        Some(refusal) => Err(refusal),
        None => onboard(http, access_token, tier(&account)).await,
    }
}

async fn onboard(http: &Client, access_token: &str, tier: &str) -> Result<String> {
    let mut operation = asked(
        http.post(wire::endpoint_under(BASE_URL, ONBOARD)?)
            .json(&json!({
                "tierId": tier,
                "metadata": { "ideType": IDE_TYPE },
            })),
        access_token,
    )
    .await?;

    for _ in 0..OPERATION_CHECKS {
        if let Some(error) = operation.get("error") {
            return Err(Error::Login(text_of(error, "message").to_owned()));
        }
        if operation.get("done").and_then(Value::as_bool) == Some(true) {
            return operation
                .get("response")
                .and_then(named)
                .ok_or_else(|| Error::Login("the account was onboarded to no project".to_owned()));
        }

        let name = text_of(&operation, "name");
        let name = name.strip_prefix(OPERATION_PREFIX).unwrap_or(name);
        if name.is_empty() {
            return Err(Error::Malformed("the onboarding has no name".to_owned()));
        }
        let checked = wire::endpoint_under(BASE_URL, &format!("/{name}"))?;
        tokio::time::sleep(OPERATION_INTERVAL).await;
        operation = asked(http.get(checked), access_token).await?;
    }
    Err(Error::Timeout)
}

async fn asked(request: RequestBuilder, access_token: &str) -> Result<Value> {
    request
        .bearer_auth(access_token)
        .header(header::USER_AGENT, hub::agent())
        .send()
        .await
        .map_err(wire::translate)?
        .error_for_status()
        .await
        .map_err(wire::translate)?
        .json()
        .await
        .map_err(wire::translate)
}

fn named(body: &Value) -> Option<String> {
    let project = body.get("cloudaicompanionProject")?;
    project
        .as_str()
        .or_else(|| project.get("id")?.as_str())
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

fn ineligibility(account: &Value) -> Option<Error> {
    if account
        .get("currentTier")
        .is_some_and(|tier| !tier.is_null())
        || default_tier(account).is_some()
    {
        return None;
    }
    let refused = account.get("ineligibleTiers")?.as_array()?.first()?;
    wire::google_verification(text_of(refused, "validationUrl")).or_else(|| {
        let reason = match text_of(refused, "reasonMessage") {
            "" => "the account may not use Antigravity",
            reason => reason,
        };
        Some(Error::Login(reason.to_owned()))
    })
}

fn tier(account: &Value) -> &str {
    default_tier(account)
        .or_else(|| tier_id(account.get("currentTier")?))
        .unwrap_or(FREE_TIER)
}

fn default_tier(account: &Value) -> Option<&str> {
    account
        .get("allowedTiers")?
        .as_array()?
        .iter()
        .find(|tier| tier.get("isDefault").and_then(Value::as_bool) == Some(true))
        .and_then(tier_id)
}

fn tier_id(tier: &Value) -> Option<&str> {
    Some(text_of(tier, "id")).filter(|id| !id.is_empty())
}
