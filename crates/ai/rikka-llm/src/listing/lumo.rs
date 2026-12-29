use serde_json::Value;

use crate::error::{Error, Result};
use crate::listing::{ListedModel, efforts, text, tokens};
use crate::transport::Transport;

const REASONING_FAMILY: &str = "lumo-";
const REASONING_LEVELS: [&str; 4] = ["none", "medium", "high", "max"];

pub async fn models(transport: &Transport) -> Result<Vec<ListedModel>> {
    let answer = transport.get().await?;
    let models = answer
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Malformed("the model listing holds no models".to_owned()))?;
    Ok(models
        .iter()
        .filter(|model| model.get("archived").and_then(Value::as_bool) != Some(true))
        .filter(|model| capability(model, "completion_chat") != Some(false))
        .filter_map(self::model)
        .collect())
}

fn model(model: &Value) -> Option<ListedModel> {
    let id = text(model, "id")?;
    let levels = id
        .starts_with(REASONING_FAMILY)
        .then(|| efforts(REASONING_LEVELS));
    let deprecated = model
        .get("deprecation")
        .is_some_and(|deprecation| !deprecation.is_null());

    Some(
        ListedModel::new(id)
            .with_name(text(model, "name"))
            .with_context(tokens(model, "max_context_length"))
            .with_vision(capability(model, "vision"))
            .with_efforts(levels)
            .with_deprecated(deprecated),
    )
}

fn capability(model: &Value, name: &str) -> Option<bool> {
    model.get("capabilities")?.get(name)?.as_bool()
}
