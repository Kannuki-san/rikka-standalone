use std::collections::BTreeMap;

use rikka_llm::wire::{Opening, text_of};
use rikka_llm::{Error, Result};
use serde_json::{Map, Value, json};

use crate::cipher::Cipher;

const DELTA: &str = "/choices/0/delta";
const TEXTS: [&str; 3] = ["content", "reasoning_content", "reasoning"];
const SERVER_TOOLS: [&str; 2] = ["chat.tool_call", "chat.tool_result"];
const LUMO_NOTICE: &str = "lumo.";
const BUSY: [&str; 2] = ["timeout", "rejected"];

pub(crate) struct Answer {
    cipher: Cipher,
    calls: BTreeMap<u64, Call>,
}

#[derive(Default)]
struct Call {
    id: String,
    arguments: String,
}

impl Answer {
    pub(crate) fn new(cipher: Cipher) -> Answer {
        Answer {
            cipher,
            calls: BTreeMap::new(),
        }
    }

    fn withhold_arguments(&mut self, call: &mut Value) -> Result<()> {
        let call = call
            .as_object_mut()
            .ok_or_else(|| Error::Malformed("a tool call is not an object".to_owned()))?;
        let index = call.get("index").and_then(Value::as_u64).unwrap_or(0);
        call.insert("index".to_owned(), json!(index));

        let withheld = self.calls.entry(index).or_default();
        if let Some(id) = call.get("id").and_then(Value::as_str)
            && !id.is_empty()
        {
            id.clone_into(&mut withheld.id);
        }
        let arguments = call
            .get_mut("function")
            .and_then(Value::as_object_mut)
            .and_then(|function| function.remove("arguments"));
        match arguments {
            Some(Value::String(piece)) => withheld.arguments.push_str(&piece),
            None | Some(Value::Null) => {}
            Some(whole) => withheld.arguments = whole.to_string(),
        }
        Ok(())
    }

    fn arguments(&self, received: String) -> String {
        let is_plain =
            received.trim().is_empty() || serde_json::from_str::<Value>(&received).is_ok();
        match is_plain {
            true => received,
            false => self.cipher.open(&received).unwrap_or(received),
        }
    }
}

impl Opening for Answer {
    fn open(&mut self, mut chunk: Value) -> Result<Option<Value>> {
        let object = text_of(&chunk, "object");
        if object.starts_with(LUMO_NOTICE) || SERVER_TOOLS.contains(&object) {
            return Ok(None);
        }
        if BUSY.contains(&text_of(&chunk["error"], "code")) {
            return Err(Error::Overloaded);
        }

        let outer = text_of(&chunk, "target").to_owned();
        let Some(delta) = chunk.pointer_mut(DELTA).and_then(Value::as_object_mut) else {
            return Ok(Some(chunk));
        };
        if delta.get("encrypted") == Some(&Value::Bool(true)) {
            for field in TEXTS {
                if let Some(Value::String(text)) = delta.get_mut(field)
                    && !text.is_empty()
                {
                    *text = self.cipher.open(text)?;
                }
            }
        }
        route(delta, &outer);
        if let Some(calls) = delta.get_mut("tool_calls").and_then(Value::as_array_mut) {
            for call in calls {
                self.withhold_arguments(call)?;
            }
        }
        Ok(Some(chunk))
    }

    fn close(&mut self) -> Result<Option<Value>> {
        let calls: Vec<Value> = std::mem::take(&mut self.calls)
            .into_iter()
            .map(|(index, Call { id, arguments })| {
                json!({
                    "index": index,
                    "id": id,
                    "function": { "arguments": self.arguments(arguments) },
                })
            })
            .collect();
        Ok((!calls.is_empty())
            .then(|| json!({ "choices": [{ "delta": { "tool_calls": calls } }] })))
    }
}

fn route(delta: &mut Map<String, Value>, outer: &str) {
    let target = delta.get("target").and_then(Value::as_str).unwrap_or(outer);
    match target {
        "" | "message" => {}
        "reasoning" => {
            if let Some(thought) = delta.remove("content") {
                delta.insert("reasoning_content".to_owned(), thought);
            }
        }
        _ => {
            delta.remove("content");
        }
    }
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Answer").finish_non_exhaustive()
    }
}
