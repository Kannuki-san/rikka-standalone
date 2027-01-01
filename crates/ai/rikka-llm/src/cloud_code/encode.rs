use std::collections::{HashMap, VecDeque};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};

use crate::cloud_code::decode::CONTINUATION_TOKEN;
use crate::cloud_code::signature::Signature;
use crate::cloud_code::{CloudCode, schema};
use crate::content::Content;
use crate::deferral::Deferral;
use crate::document::{Document, DocumentSource};
use crate::effort::{Effort, Reveal};
use crate::message::Message;
use crate::random;
use crate::request::Request;
use crate::role::Role;
use crate::tool_choice::ToolChoice;
use crate::tool_result::{Output, ToolResult};
use crate::tool_use::ToolUse;
use crate::vendor::Vendor;
use rikka_tool::Media;
use rikka_tool::Tool;
use rikka_tool::{Image, ImageSource};

const UNSIGNED: &str = "skip_thought_signature_validator";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Gemini,
    Claude,
}

impl Family {
    fn from_model(model: &str) -> Family {
        match model.to_ascii_lowercase().contains("claude") {
            true => Family::Claude,
            false => Family::Gemini,
        }
    }
}

pub(super) fn body(request: &Request, cloud: &CloudCode, continuation: Option<&str>) -> Value {
    let level = cloud
        .model
        .nearest_effort(request.effort.unwrap_or_default());
    let model = match (request.model.as_deref(), level) {
        (Some(model), _) => model.to_owned(),
        (None, Some(level)) => format!("{}-{}", cloud.model.id(), level.id()),
        (None, None) => cloud.model.id().to_owned(),
    };

    json!({
        "project": cloud.project,
        "requestId": format!("agent-{}", random::uuid()),
        "request": inner(request, cloud, Family::from_model(&model), level, continuation),
        "model": model,
        "userAgent": "antigravity",
        "requestType": "agent",
    })
}

fn inner(
    request: &Request,
    cloud: &CloudCode,
    family: Family,
    level: Option<Effort>,
    continuation: Option<&str>,
) -> Value {
    let mut inner = Map::new();
    inner.insert("contents".to_owned(), contents(request, family));

    if !request.system.is_empty() {
        let parts: Vec<Value> = request
            .system
            .iter()
            .map(|text| json!({ "text": text.as_str() }))
            .collect();
        inner.insert(
            "systemInstruction".to_owned(),
            json!({ "role": "user", "parts": parts }),
        );
    }
    let declared = Deferral::new(request).eager();
    if !declared.is_empty() {
        inner.insert(
            "tools".to_owned(),
            json!([{ "functionDeclarations": declarations(&declared) }]),
        );
        inner.insert("toolConfig".to_owned(), tool_config(request, family));
    }
    if let Some(config) = generation(request, family, cloud.model.output(), level) {
        inner.insert("generationConfig".to_owned(), config);
    }
    inner.insert(
        "sessionId".to_owned(),
        json!(request.cache_key.as_deref().unwrap_or(&cloud.session)),
    );
    if let Some(token) = continuation {
        inner.insert(CONTINUATION_TOKEN.to_owned(), json!(token));
    }

    Value::Object(inner)
}

#[derive(Debug, Default)]
struct Pairing<'a> {
    issued: usize,
    unanswered: HashMap<&'a str, VecDeque<IssuedCall<'a>>>,
}

#[derive(Debug, Clone)]
struct IssuedCall<'a> {
    id: String,
    name: &'a str,
}

impl<'a> Pairing<'a> {
    fn issue(&mut self, call: &'a ToolUse) -> IssuedCall<'a> {
        self.issued += 1;
        let request = IssuedCall {
            id: format!("call_{}", self.issued),
            name: call.name(),
        };

        self.unanswered
            .entry(call.id())
            .or_default()
            .push_back(request.clone());
        request
    }

    fn pair_result(&mut self, result: &ToolResult) -> Option<IssuedCall<'a>> {
        self.unanswered.get_mut(result.id())?.pop_front()
    }
}

fn contents(request: &Request, family: Family) -> Value {
    let mut pairing = Pairing::default();
    let mut turns: Vec<Value> = request
        .messages
        .iter()
        .filter_map(|message| turn(message, &mut pairing, family))
        .collect();

    let opens_with_model = turns
        .first()
        .and_then(|turn| turn.get("role"))
        .and_then(Value::as_str)
        == Some("model");
    if family == Family::Gemini && opens_with_model {
        turns.insert(0, json!({ "role": "user", "parts": [{ "text": "" }] }));
    }
    Value::Array(turns)
}

fn turn<'a>(message: &'a Message, pairing: &mut Pairing<'a>, family: Family) -> Option<Value> {
    let role = match message.role() {
        Role::Assistant => "model",
        Role::User | Role::System => "user",
    };

    let mut parts: Vec<Value> = Vec::new();
    let mut signed_calls: HashMap<String, String> = HashMap::new();
    let mut signed_text: Option<String> = None;
    for content in message.content() {
        if let Content::Reasoning(reasoning) = content
            && let Some(signature) = Signature::read(reasoning)
        {
            match signature {
                Signature::Call { id, signature } => {
                    signed_calls.insert(id, signature);
                }
                Signature::Text { signature } => signed_text = Some(signature),
            }
            continue;
        }

        let signature = match content {
            Content::Text(_) => signed_text.take(),
            Content::ToolUse(call) => signed_calls.remove(call.id()),
            _ => None,
        };
        if let Some(mut part) = part(content, pairing) {
            if let (Family::Gemini, Some(signature)) = (family, signature) {
                part["thoughtSignature"] = json!(signature);
            }
            parts.push(part);
        }
    }

    if family == Family::Gemini {
        if let Some(signature) = signed_text {
            parts.push(json!({ "text": "", "thoughtSignature": signature }));
        }
        sign_first_call(&mut parts);
    }
    (!parts.is_empty()).then(|| json!({ "role": role, "parts": parts }))
}

fn part<'a>(content: &'a Content, pairing: &mut Pairing<'a>) -> Option<Value> {
    match content {
        Content::Text(text) => {
            (!text.as_str().is_empty()).then(|| json!({ "text": text.as_str() }))
        }
        Content::Image(image) => Some(inline_image(image)),
        Content::Document(document) => Some(inline_document(document)),
        Content::ToolUse(call) => {
            let issued = pairing.issue(call);
            Some(json!({
                "functionCall": {
                    "id": issued.id,
                    "name": issued.name,
                    "args": call.input(),
                }
            }))
        }
        Content::ToolResult(result) => pairing
            .pair_result(result)
            .map(|call| answer(result, &call)),
        Content::Reasoning(reasoning) => reasoning.replay(Vendor::Antigravity).cloned(),
    }
}

fn sign_first_call(parts: &mut [Value]) {
    if let Some(call) = parts
        .iter_mut()
        .find(|part| part.get("functionCall").is_some())
        && call.get("thoughtSignature").is_none()
    {
        call["thoughtSignature"] = json!(UNSIGNED);
    }
}

fn inline_image(image: &Image) -> Value {
    match image.source() {
        ImageSource::Inline { media, data } => json!({
            "inlineData": { "mimeType": media.mime(), "data": STANDARD.encode(data) }
        }),
        ImageSource::Url(url) => json!({
            "fileData": { "mimeType": Media::Png.mime(), "fileUri": url }
        }),
    }
}

fn inline_document(document: &Document) -> Value {
    match document.source() {
        DocumentSource::Inline { media, data } if *media == Media::PlainText => {
            json!({ "text": String::from_utf8_lossy(data) })
        }
        DocumentSource::Inline { media, data } => json!({
            "inlineData": { "mimeType": media.mime(), "data": STANDARD.encode(data) }
        }),
        DocumentSource::Url(url) => json!({
            "fileData": { "mimeType": Media::Pdf.mime(), "fileUri": url }
        }),
    }
}

fn answer(result: &ToolResult, call: &IssuedCall<'_>) -> Value {
    let told = match result.is_failed() {
        true => "error",
        false => "result",
    };
    let mut response = json!({
        "id": call.id,
        "name": call.name,
        "response": { told: result.text() },
    });

    let pictures: Vec<Value> = result
        .output()
        .iter()
        .filter_map(|output| match output {
            Output::Image(image) => Some(inline_image(image)),
            Output::Text(_) | Output::Reference(_) => None,
        })
        .collect();
    if !pictures.is_empty() {
        response["parts"] = Value::Array(pictures);
    }
    json!({ "functionResponse": response })
}

fn declarations(tools: &[&Tool]) -> Vec<Value> {
    tools
        .iter()
        .map(|tool| {
            json!({
                "name": tool.name(),
                "description": tool.description(),
                "parameters": schema::gemini(tool.schema()),
            })
        })
        .collect()
}

fn tool_config(request: &Request, family: Family) -> Value {
    let mode = match (&request.tool_choice, family) {
        (ToolChoice::None, _) => "NONE",
        (_, Family::Claude) => "VALIDATED",
        (ToolChoice::Auto, Family::Gemini) => "AUTO",
        (ToolChoice::Any | ToolChoice::Named(_), Family::Gemini) => "ANY",
    };
    let mut config = json!({ "mode": mode });
    if let ToolChoice::Named(name) = &request.tool_choice {
        config["allowedFunctionNames"] = json!([name]);
    }
    json!({ "functionCallingConfig": config })
}

fn generation(
    request: &Request,
    family: Family,
    ceiling: u32,
    level: Option<Effort>,
) -> Option<Value> {
    let mut config = Map::new();

    if let Some(temperature) = request.temperature {
        config.insert("temperature".to_owned(), json!(temperature));
    }
    if let Some(top_p) = request.top_p {
        config.insert("topP".to_owned(), json!(top_p));
    }
    if !request.stop.is_empty() {
        config.insert("stopSequences".to_owned(), json!(request.stop));
    }
    if let (Some(tokens), Family::Claude) = (request.max_tokens, family) {
        let tokens = match ceiling {
            0 => tokens,
            ceiling => tokens.min(ceiling),
        };
        config.insert("maxOutputTokens".to_owned(), json!(tokens));
    }
    if let Some(thinking) = thinking(request, level) {
        config.insert("thinkingConfig".to_owned(), thinking);
    }
    if let Some(format) = &request.format {
        config.insert("responseMimeType".to_owned(), json!("application/json"));
        config.insert(
            "responseSchema".to_owned(),
            schema::gemini(&format.schema()),
        );
    }

    (!config.is_empty()).then_some(Value::Object(config))
}

fn thinking(request: &Request, level: Option<Effort>) -> Option<Value> {
    let mut config = Map::new();
    if let Some(level) = level.and_then(Effort::name) {
        config.insert(
            "thinkingLevel".to_owned(),
            json!(level.to_ascii_uppercase()),
        );
    }
    if request.reveal == Reveal::Summary {
        config.insert("includeThoughts".to_owned(), json!(true));
    }
    (!config.is_empty()).then_some(Value::Object(config))
}
