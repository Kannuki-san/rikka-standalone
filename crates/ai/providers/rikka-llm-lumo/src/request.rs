use rikka_llm::wire::text_of;
use rikka_llm::{Error, Result};
use rikka_proton_api::base64;
use serde_json::{Value, json};

use crate::cipher::Cipher;

const TOOL_CALL_ROLE: &str = "lumo_tool_call";
const SCHEMA_DRAFT: &str = "https://json-schema.org/draft/2020-12/schema";
const INLINE: &str = ";base64,";

pub(crate) fn sealed(mut body: Value, cipher: &Cipher) -> Result<Value> {
    let mut turns = Vec::new();
    for message in listed(&body["messages"]) {
        turn(message, cipher, &mut turns)?;
    }
    body["messages"] = Value::Array(turns);

    let tools: Vec<Value> = listed(&body["tools"]).iter().map(tool).collect();
    if let Some(fields) = body.as_object_mut() {
        fields.remove("parallel_tool_calls");
        match tools.is_empty() {
            true => fields.remove("tools"),
            false => fields.insert("tools".to_owned(), Value::Array(tools)),
        };
    }
    Ok(body)
}

fn turn(message: &Value, cipher: &Cipher, turns: &mut Vec<Value>) -> Result<()> {
    let role = text_of(message, "role");
    match &message["content"] {
        Value::String(text) => turns.push(sealed_turn(role, text, cipher)?),
        Value::Array(parts) => {
            let parts = parts
                .iter()
                .map(|part| sealed_part(part, cipher))
                .collect::<Result<Vec<_>>>()?;
            turns.push(json!({ "role": role, "content": parts, "encrypted": true }));
        }
        _ => {}
    }
    for call in listed(&message["tool_calls"]) {
        let function = &call["function"];
        let written = text_of(function, "arguments");
        let arguments = serde_json::from_str(written).unwrap_or_else(|_| json!(written));
        let call = json!({
            "id": call["id"],
            "name": function["name"],
            "arguments": arguments,
        });
        turns.push(sealed_turn(TOOL_CALL_ROLE, &call.to_string(), cipher)?);
    }
    Ok(())
}

fn sealed_turn(role: &str, text: &str, cipher: &Cipher) -> Result<Value> {
    Ok(json!({ "role": role, "content": cipher.seal(text)?, "encrypted": true }))
}

fn sealed_part(part: &Value, cipher: &Cipher) -> Result<Value> {
    match text_of(part, "type") {
        "text" => Ok(json!({
            "type": "text",
            "text": cipher.seal(text_of(part, "text"))?,
            "encrypted": true,
        })),
        "image_url" => {
            let bytes = text_of(&part["image_url"], "url")
                .split_once(INLINE)
                .and_then(|(_, data)| base64::decode(data).ok())
                .ok_or(unsupported("images given by address"))?;
            let sealed = cipher.seal(bytes)?;
            Ok(json!({
                "type": "image_url",
                "image_url": {
                    "url": format!("data:application/octet-stream{INLINE}{sealed}"),
                    "encrypted": true,
                },
            }))
        }
        _ => Err(unsupported("documents other than plain text")),
    }
}

fn unsupported(feature: &'static str) -> Error {
    Error::Unsupported {
        provider: "Lumo",
        feature,
    }
}

fn tool(tool: &Value) -> Value {
    let function = &tool["function"];
    let mut parameters = function["parameters"].clone();
    if let Some(schema) = parameters.as_object_mut() {
        schema
            .entry("$schema")
            .or_insert_with(|| json!(SCHEMA_DRAFT));
        schema.entry("type").or_insert_with(|| json!("object"));
        schema.entry("properties").or_insert_with(|| json!({}));
    }
    json!({
        "type": "function",
        "function": {
            "name": function["name"],
            "description": function["description"],
            "parameters": parameters,
        },
    })
}

fn listed(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
