use rikka_net::HeaderMap;
use serde_json::{Map, Value, json};

use crate::effort::Effort;
use crate::error::{Error, Result};
use crate::listing::{ListedModel, output_tokens, text, tokens};
use crate::request::Request;
use crate::transport::Transport;

pub async fn models(
    transport: &Transport,
    project: &str,
    headers: &HeaderMap,
) -> Result<Vec<ListedModel>> {
    let answer = transport
        .post(json!({ "project": project }), &Request::default(), headers)
        .await?;
    let models = answer
        .get("models")
        .and_then(Value::as_object)
        .ok_or_else(|| Error::Malformed("the model listing holds no models".to_owned()))?;

    let mut folded: Vec<Folded> = Vec::new();
    for id in agent_lineup(&answer, models) {
        let Some(model) = models.get(id).filter(|model| !is_withheld(model)) else {
            continue;
        };
        let (base, level) = match variant(&answer, id, model) {
            Some((base, level)) => (base, Some(level)),
            None => (id, None),
        };
        match folded.iter_mut().find(|held| held.base == base) {
            Some(held) => held.levels.extend(level),
            None => folded.push(Folded {
                base,
                model,
                levels: level.into_iter().collect(),
            }),
        }
    }
    Ok(folded.into_iter().map(Folded::listed).collect())
}

struct Folded<'a> {
    base: &'a str,
    model: &'a Value,
    levels: Vec<Effort>,
}

impl Folded<'_> {
    fn listed(self) -> ListedModel {
        let name = text(self.model, "displayName").map(|name| match self.levels.is_empty() {
            true => name,
            false => unlevelled(&name).to_owned(),
        });
        ListedModel::new(self.base)
            .with_name(name)
            .with_context(tokens(self.model, "maxTokens"))
            .with_output(output_tokens(self.model, "maxOutputTokens"))
            .with_vision(self.model.get("supportsImages").and_then(Value::as_bool))
            .with_efforts(Some(self.levels))
    }
}

fn agent_lineup<'a>(answer: &'a Value, models: &'a Map<String, Value>) -> Vec<&'a str> {
    let sorted: Vec<&str> = answer
        .get("agentModelSorts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|sort| sort.get("groups").and_then(Value::as_array))
        .flatten()
        .filter_map(|group| group.get("modelIds").and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !sorted.is_empty() {
        return sorted;
    }
    models
        .iter()
        .filter(|(_, model)| text(model, "displayName").is_some())
        .map(|(id, _)| id.as_str())
        .collect()
}

fn is_withheld(model: &Value) -> bool {
    ["disabled", "isInternal"]
        .into_iter()
        .any(|field| model.get(field).and_then(Value::as_bool) == Some(true))
}

fn variant<'a>(answer: &Value, id: &'a str, model: &Value) -> Option<(&'a str, Effort)> {
    let (base, suffix) = id.rsplit_once('-')?;
    let level = Effort::from_id(suffix).filter(|level| *level != Effort::Off)?;
    let is_leveled = model
        .get("thinkingLevel")
        .is_some_and(|level| !level.is_null());
    (is_leveled || is_grouped(answer, base, suffix)).then_some((base, level))
}

fn is_grouped(answer: &Value, base: &str, suffix: &str) -> bool {
    answer
        .get("groupedModels")
        .and_then(|groups| groups.get(base)?.get("supportedThinkingLevels")?.as_array())
        .into_iter()
        .flatten()
        .any(|level| level.get("thinkingSuffix").and_then(Value::as_str) == Some(suffix))
}

fn unlevelled(name: &str) -> &str {
    match name.rsplit_once(" (") {
        Some((base, level)) if level.ends_with(')') => base,
        _ => name,
    }
}
