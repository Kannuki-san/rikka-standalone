use rikka_llm::{
    Content, Effort, Error, Format, Message, ModelInfo, Request, Reveal, Stop, Tool, ToolChoice,
    ToolResult, ToolUse,
};
use rikka_test_llm::{Exchange, Reply, Server};
use serde_json::{Value, json};

use crate::support::{answer, events, finished, sent};

const UNSIGNED: &str = "skip_thought_signature_validator";

fn frame(parts: &Value, finish: Option<&str>) -> String {
    let mut candidate = json!({ "content": { "role": "model", "parts": parts } });
    if let Some(finish) = finish {
        candidate["finishReason"] = json!(finish);
    }
    json!({ "response": {
        "responseId": "r1",
        "modelVersion": "gemini-4-hydrogen",
        "candidates": [candidate],
    }})
    .to_string()
}

fn streaming(frames: &[String]) -> Server {
    let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
    Server::streaming(&frames)
}

#[tokio::test]
async fn request_is_wrapped_in_envelope() {
    let server = Server::streaming(&[]);
    let model = server.cloud_code("gemini-3-flash");
    let request = model
        .chat()
        .system("be brief")
        .cache_key("thread-1")
        .max_tokens(4096)
        .user("hi")
        .build();
    let body = sent(&model, &request, &server).await;

    assert_eq!(body["model"], json!("gemini-3-flash"));
    assert_eq!(body["project"], json!("projects/42"));
    assert_eq!(body["requestType"], json!("agent"));
    let inner = &body["request"];
    assert_eq!(inner["sessionId"], json!("thread-1"));
    assert_eq!(
        inner["systemInstruction"],
        json!({ "role": "user", "parts": [{ "text": "be brief" }] })
    );
    assert_eq!(
        inner["contents"],
        json!([{ "role": "user", "parts": [{ "text": "hi" }] }])
    );
    assert_eq!(inner["generationConfig"], json!(null));
}

#[tokio::test]
async fn tools_follow_the_model_family() {
    let tool = Tool::new("get_weather")
        .description("Get current weather")
        .string("city", "City name")
        .string("units", "Units")
        .optional("units")
        .strict(true)
        .build()
        .expect("tool should be valid");

    for (model, choice, mode, ceiling) in [
        ("gemini-3-flash", ToolChoice::Auto, "AUTO", json!(null)),
        ("gemini-3-flash", ToolChoice::Any, "ANY", json!(null)),
        (
            "claude-sonnet-5-5",
            ToolChoice::Auto,
            "VALIDATED",
            json!(64_000),
        ),
        ("claude-sonnet-5-5", ToolChoice::None, "NONE", json!(64_000)),
    ] {
        let server = Server::streaming(&[]);
        let model = server.cloud_code(model);
        let request = model
            .chat()
            .tool(tool.clone())
            .tool_choice(choice)
            .max_tokens(128_000)
            .user("hi")
            .build();
        let inner = sent(&model, &request, &server).await["request"].clone();

        let declaration = &inner["tools"][0]["functionDeclarations"][0];
        assert_eq!(declaration["name"], json!("get_weather"));
        let parameters = &declaration["parameters"];
        assert_eq!(parameters["properties"]["units"]["nullable"], json!(true));
        assert!(parameters["additionalProperties"].is_null());
        assert_eq!(
            inner["toolConfig"]["functionCallingConfig"]["mode"],
            json!(mode)
        );
        assert_eq!(inner["generationConfig"]["maxOutputTokens"], ceiling);
    }
}

#[tokio::test]
async fn schemas_are_flattened_for_google() {
    let text = json!({ "type": "string" });
    let cases = [
        (
            json!({
                "allOf": [{ "properties": { "a": text }, "required": ["a"] }],
                "properties": { "b": text },
                "required": ["b", "a"],
            }),
            json!({ "properties": { "a": text, "b": text }, "required": ["a", "b"] }),
        ),
        (
            json!({
                "properties": { "b": text },
                "allOf": [{ "properties": { "a": text } }],
            }),
            json!({ "properties": { "a": text, "b": text } }),
        ),
        (
            json!({
                "properties": { "place": { "$ref": "#/$defs/Place", "description": "Where" } },
                "$defs": { "Place": { "type": "string", "description": "A place" } },
            }),
            json!({ "properties": { "place": { "type": "string", "description": "Where" } } }),
        ),
        (
            json!({
                "properties": { "tree": { "$ref": "#/$defs/Node" } },
                "$defs": { "Node": {
                    "type": "object",
                    "properties": { "next": { "$ref": "#/$defs/Node" } },
                }},
            }),
            json!({ "properties": { "tree": {
                "type": "object",
                "properties": { "next": { "type": "object" } },
            }}}),
        ),
        (
            json!({ "properties": {
                "level": { "type": "integer", "enum": [1, 2] },
                "name": { "anyOf": [text, { "type": "null" }] },
            }}),
            json!({ "properties": {
                "level": { "type": "integer" },
                "name": { "anyOf": [text], "nullable": true },
            }}),
        ),
    ];

    for (schema, flat) in cases {
        let server = Server::streaming(&[]);
        let model = server.cloud_code("gemini-3-flash");
        let request = model
            .chat()
            .format(Format::from_schema("answer", schema).lenient())
            .user("hi")
            .build();
        let body = sent(&model, &request, &server).await;
        assert_eq!(body["request"]["generationConfig"]["responseSchema"], flat);
    }
}

#[tokio::test]
async fn reasoning_level_picks_the_listed_variant() {
    let listed =
        ModelInfo::new("gemini-4-hydrogen", "Gemini 4 Hydrogen", 1_048_576, 262_144).with_efforts(
            vec![Effort::Low, Effort::Medium, Effort::High, Effort::XHigh],
        );
    for (effort, variant, level) in [
        (Some(Effort::Max), "gemini-4-hydrogen-xhigh", "XHIGH"),
        (Some(Effort::Low), "gemini-4-hydrogen-low", "LOW"),
        (Some(Effort::Off), "gemini-4-hydrogen-low", "LOW"),
        (None, "gemini-4-hydrogen-medium", "MEDIUM"),
    ] {
        let server = Server::streaming(&[]);
        let model = server.listed_cloud_code(listed.clone());
        let chat = model.chat().reveal(Reveal::Summary).user("hi");
        let request = match effort {
            Some(effort) => chat.effort(effort),
            None => chat,
        }
        .build();
        let body = sent(&model, &request, &server).await;

        assert_eq!(model.name(), "gemini-4-hydrogen");
        assert_eq!(body["model"], json!(variant), "{effort:?}");
        assert_eq!(
            body["request"]["generationConfig"]["thinkingConfig"],
            json!({ "thinkingLevel": level, "includeThoughts": true }),
            "{effort:?}"
        );
    }
}

#[tokio::test]
async fn results_answer_their_own_calls() {
    let server = Server::streaming(&[]);
    let model = server.cloud_code("gemini-3-flash");
    let request = model
        .chat()
        .message(Message::tool_results([ToolResult::new("call_0", "lost")]))
        .user("read it then write it")
        .assistant(ToolUse::new("call_7", "read", json!({ "path": "a" })))
        .message(Message::tool_results([ToolResult::new(
            "call_7",
            "what a says",
        )]))
        .assistant(ToolUse::new("call_7", "write", json!({ "path": "b" })))
        .message(Message::tool_results([ToolResult::failed(
            "call_7",
            "read-only",
        )]))
        .build();
    let contents = sent(&model, &request, &server).await["request"]["contents"].clone();

    assert_eq!(contents.as_array().map(Vec::len), Some(5));
    let read = &contents[1]["parts"][0];
    let read_back = &contents[2]["parts"][0]["functionResponse"];
    let write = &contents[3]["parts"][0];
    let written_back = &contents[4]["parts"][0]["functionResponse"];
    assert_eq!(read["thoughtSignature"], json!(UNSIGNED));
    assert_ne!(read["functionCall"]["id"], write["functionCall"]["id"]);
    assert_eq!(read_back["id"], read["functionCall"]["id"]);
    assert_eq!(read_back["response"], json!({ "result": "what a says" }));
    assert_eq!(written_back["id"], write["functionCall"]["id"]);
    assert_eq!(written_back["name"], json!("write"));
    assert_eq!(written_back["response"], json!({ "error": "read-only" }));
}

#[tokio::test]
async fn streamed_text_is_one_piece_whatever_it_is_signed_with() {
    let usage = json!({ "response": { "usageMetadata": {
        "promptTokenCount": 10,
        "candidatesTokenCount": 2,
        "thoughtsTokenCount": 3,
        "cachedContentTokenCount": 4,
    }}});
    let server = streaming(&[
        frame(&json!([{ "text": "Hel" }]), None),
        frame(
            &json!([{ "text": "lo", "thoughtSignature": "sig" }]),
            Some("STOP"),
        ),
        usage.to_string(),
    ]);
    let model = server.cloud_code("gemini-3-flash");
    let response = answer(&model, &model.chat().user("hi").build())
        .await
        .expect("stream should finish");

    assert_eq!(response.text(), "Hello");
    assert_eq!(response.stop(), &Stop::End);
    let usage = response.usage();
    assert_eq!(
        (usage.cache_read, usage.input, usage.output, usage.reasoning),
        (4, 6, 5, 3)
    );

    let request = model
        .chat()
        .user("hi")
        .message(response.into_message())
        .user("more")
        .build();
    let body = sent(&model, &request, &server).await;
    assert_eq!(
        body["request"]["contents"][1]["parts"],
        json!([{ "text": "Hello", "thoughtSignature": "sig" }])
    );
}

async fn replayed(server: &Server, model: &str) -> (Vec<String>, Value) {
    let model = server.cloud_code(model);
    let told = events(&model, &model.chat().user("read them").build()).await;
    let response = finished(&told).clone();
    assert_eq!(response.stop(), &Stop::ToolUse);
    let ids = response
        .tool_calls()
        .map(|call| call.id().to_owned())
        .collect();

    let restored: Vec<Content> = response
        .into_message()
        .into_content()
        .into_iter()
        .map(|content| match content {
            Content::ToolUse(call) => {
                Content::ToolUse(ToolUse::new(call.id(), call.name(), call.input().clone()))
            }
            Content::Reasoning(reasoning) => {
                let saved = serde_json::to_value(&reasoning).expect("reasoning should be saved");
                Content::Reasoning(serde_json::from_value(saved).expect("reasoning should be read"))
            }
            content => content,
        })
        .collect();
    let request: Request = model
        .chat()
        .user("read them")
        .message(Message::assistant(restored))
        .build();
    let body = sent(&model, &request, server).await;
    (ids, body["request"]["contents"][1]["parts"].clone())
}

#[tokio::test]
async fn signatures_outlive_a_saved_conversation() {
    let gemini = streaming(&[frame(
        &json!([
            { "text": "looking", "thought": true },
            { "functionCall": { "name": "read", "args": { "path": "a" } }, "thoughtSignature": "sig" },
            { "functionCall": { "name": "read", "args": { "path": "b" } } },
        ]),
        Some("STOP"),
    )]);
    let (ids, parts) = replayed(&gemini, "gemini-3-flash").await;
    assert_ne!(ids[0], ids[1]);
    assert_eq!(parts.as_array().map(Vec::len), Some(2));
    assert_eq!(parts[0]["functionCall"]["args"], json!({ "path": "a" }));
    assert_eq!(parts[0]["thoughtSignature"], json!("sig"));
    assert_eq!(parts[1]["thoughtSignature"], json!(null));

    let claude = streaming(&[
        frame(&json!([{ "text": "look", "thought": true }]), None),
        frame(&json!([{ "text": "ing", "thought": true }]), None),
        frame(
            &json!([{ "text": "", "thought": true, "thoughtSignature": "sig" }]),
            None,
        ),
        frame(
            &json!([{ "functionCall": { "id": "toolu_1", "name": "read", "args": {} } }]),
            Some("STOP"),
        ),
    ]);
    let (ids, parts) = replayed(&claude, "claude-sonnet-5-5").await;
    assert_eq!(ids, ["toolu_1"]);
    assert_eq!(
        parts[0],
        json!({ "text": "looking", "thought": true, "thoughtSignature": "sig" })
    );
    assert_eq!(parts[1]["functionCall"]["name"], json!("read"));
    assert_eq!(parts[1]["thoughtSignature"], json!(null));
}

#[tokio::test]
async fn continued_answer_is_followed_to_its_end() {
    let counted = |text: &str, prompt: u64, output: u64, token: Option<&str>| {
        let mut candidate = json!({
            "content": { "parts": [{ "text": text }] },
            "finishReason": "STOP",
            "continuationToken": "unused",
        });
        if let Some(token) = token {
            candidate["finishReason"] = json!("CONTINUATION");
            candidate["continuationToken"] = json!(token);
        }
        let usage = json!({ "promptTokenCount": prompt, "candidatesTokenCount": output });
        [
            json!({ "response": { "candidates": [candidate] } }).to_string(),
            json!({ "response": { "usageMetadata": usage } }).to_string(),
        ]
    };
    let server = Server::routed(move |exchange: &Exchange| {
        let asked = exchange.body().expect("the request should have a body");
        let leg = match asked["request"]["continuationToken"].as_str() {
            None => counted("one ", 10, 2, Some("second")),
            Some("second") => counted("two ", 10, 3, Some("third")),
            Some(_) => counted("three", 10, 4, None),
        };
        Reply::events(&leg.each_ref().map(String::as_str))
    });
    let model = server.cloud_code("gemini-3-flash");
    let response = answer(&model, &model.chat().user("count").build())
        .await
        .expect("the answer should end");

    assert_eq!(response.text(), "one two three");
    assert_eq!(response.stop(), &Stop::End);
    assert_eq!((response.usage().input, response.usage().output), (10, 9));
    let asked = server.requests();
    assert_eq!(asked.len(), 3);
    assert_eq!(asked[2]["request"]["continuationToken"], json!("third"));
    assert_eq!(
        asked[2]["request"]["contents"],
        asked[0]["request"]["contents"]
    );
}

#[tokio::test]
async fn unfinished_answers_are_errors() {
    let half = frame(&json!([{ "text": "half" }]), None);
    let blocked = json!({ "response": { "promptFeedback": { "blockReason": "SAFETY" } } });
    let exhausted = json!({ "error": {
        "code": 429,
        "message": "You have exhausted your capacity on this model.",
        "status": "RESOURCE_EXHAUSTED",
        "details": [{
            "@type": "type.googleapis.com/google.rpc.ErrorInfo",
            "reason": "QUOTA_EXHAUSTED",
            "domain": "cloudcode-pa.googleapis.com",
        }],
    }});
    let respond = async |last: Option<String>| {
        let frames: Vec<String> = std::iter::once(half.clone()).chain(last).collect();
        let server = streaming(&frames);
        let model = server.cloud_code("gemini-3-flash");
        answer(&model, &model.chat().user("hi").build()).await
    };

    let cut = respond(None).await;
    assert!(matches!(cut, Err(Error::Transport(_))), "{cut:?}");
    let refused = respond(Some(blocked.to_string())).await;
    assert!(
        matches!(&refused, Err(Error::Declined(reason)) if reason == "SAFETY"),
        "{refused:?}"
    );
    let spent = respond(Some(exhausted.to_string())).await;
    assert!(matches!(spent, Err(Error::QuotaExceeded)), "{spent:?}");
}
