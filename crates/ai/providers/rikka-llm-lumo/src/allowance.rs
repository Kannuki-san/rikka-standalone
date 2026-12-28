use serde_json::Value;

use rikka_llm::wire;
use rikka_llm::{Scope, Span, Window};

const POOLS: [(&str, &str); 2] = [("lite", "Lumo Lite"), ("max", "Lumo Max")];

pub(super) fn read(body: &Value) -> Vec<Window> {
    POOLS
        .into_iter()
        .filter_map(|(field, name)| {
            let left = body.get("limits")?.get(field)?.as_i64()?;
            Some(wire::remaining(
                Scope::Part(name.to_owned()),
                Span::Unnamed,
                u64::try_from(left).unwrap_or(0),
            ))
        })
        .collect()
}
