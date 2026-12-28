use rikka_llm::{
    Content, Document, Effort, Error, Event, Image, Message, Stop, Tool, ToolResult, ToolUse,
};
use serde_json::{Value, json};

use crate::support::lumo;

const DONE: &str = "[DONE]";

fn delta(delta: &Value) -> String {
    json!({ "id": "c", "model": "lumo-max", "choices": [{ "index": 0, "delta": delta }] })
        .to_string()
}

fn stopped(reason: &str) -> String {
    json!({ "id": "c", "choices": [{ "index": 0, "delta": {}, "finish_reason": reason }] })
        .to_string()
}

fn weather() -> Tool {
    Tool::new("get_weather")
        .description("The weather somewhere")
        .string("location", "City name")
        .build()
        .unwrap()
}

#[tokio::test]
async fn whole_conversation_travels_sealed() {
    let (server, model) = lumo(|body, exchange| {
        let turns = body["messages"].as_array().unwrap();
        let roles: Vec<&str> = turns
            .iter()
            .map(|turn| turn["role"].as_str().unwrap())
            .collect();
        assert_eq!(
            roles,
            ["system", "user", "assistant", "lumo_tool_call", "tool"]
        );
        assert!(turns.iter().all(|turn| turn["encrypted"] == true));

        assert_eq!(exchange.text(&turns[0]["content"]), "be brief");
        let parts = &turns[1]["content"];
        assert_eq!(exchange.text(&parts[0]["text"]), "what is this");
        assert_eq!(parts[0]["encrypted"], true);
        let image = &parts[1]["image_url"];
        let data = image["url"]
            .as_str()
            .unwrap()
            .strip_prefix("data:application/octet-stream;base64,")
            .unwrap();
        assert_eq!(exchange.read(&json!(data)), [0x89, 0x50]);
        assert_eq!(image["encrypted"], true);
        assert_eq!(exchange.text(&turns[2]["content"]), "checking");
        let call: Value = serde_json::from_str(&exchange.text(&turns[3]["content"])).unwrap();
        assert_eq!(
            call,
            json!({ "id": "call_1", "name": "get_weather", "arguments": { "location": "Tokyo" } })
        );
        assert_eq!(exchange.text(&turns[4]["content"]), "28C");

        vec![
            delta(&json!({ "content": exchange.seal("sunny"), "encrypted": true })),
            stopped("stop"),
            DONE.to_owned(),
        ]
    });

    let request = model
        .chat()
        .system("be brief")
        .effort(Effort::Max)
        .tool(weather())
        .user(vec![
            Content::text("what is this"),
            Content::Image(Image::png([0x89, 0x50])),
        ])
        .assistant(vec![
            Content::text("checking"),
            Content::ToolUse(ToolUse::new(
                "call_1",
                "get_weather",
                json!({ "location": "Tokyo" }),
            )),
        ])
        .message(Message::tool_results([ToolResult::new("call_1", "28C")]))
        .build();
    let response = model.send(&request).await.unwrap();
    assert_eq!(response.text(), "sunny");

    let body = server.last();
    assert_eq!(body["stream"], true);
    assert_eq!(body["reasoning_effort"], "max");
    assert_eq!(body["lumo"]["client_type"], "frontend");
    assert!(body.get("parallel_tool_calls").is_none());
    let parameters = &body["tools"][0]["function"]["parameters"];
    assert_eq!(
        parameters["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    let sent = body.to_string();
    for plain in ["be brief", "what is this", "checking", "Tokyo", "28C"] {
        assert!(!sent.contains(plain), "{plain:?} left in the clear");
    }

    model.send(&request).await.unwrap();
    assert_ne!(
        server.last()["lumo"]["request_id"],
        body["lumo"]["request_id"]
    );
}

#[tokio::test]
async fn streamed_answer_is_opened() {
    let (_server, model) = lumo(|_, exchange| {
        let arguments = exchange.seal(r#"{"location":"Tokyo"}"#);
        let (head, tail) = arguments.split_at(10);
        vec![
            json!({ "object": "lumo.max_wait", "wait": 10 }).to_string(),
            delta(&json!({ "reasoning_content": exchange.seal("hm, "), "encrypted": true })),
            delta(&json!({ "content": exchange.seal("where"), "encrypted": true, "target": "reasoning" })),
            json!({ "object": "chat.tool_call", "tool_call": { "id": "s", "name": "web_search" } })
                .to_string(),
            delta(&json!({ "content": exchange.seal("a title"), "encrypted": true, "target": "title" })),
            delta(&json!({ "content": exchange.seal("let me "), "encrypted": true })),
            delta(&json!({ "content": "look" })),
            delta(&json!({ "tool_calls": [
                { "index": 0, "id": "call_1", "function": { "name": "get_weather", "arguments": head } },
                { "index": 1, "id": "call_2", "function": { "name": "get_weather", "arguments": "{}" } },
            ] })),
            delta(&json!({ "tool_calls": [{ "index": 0, "function": { "arguments": tail } }] })),
            stopped("tool_calls"),
            json!({ "id": "c", "choices": [], "usage": { "prompt_tokens": 12, "completion_tokens": 3 } })
                .to_string(),
            DONE.to_owned(),
        ]
    });

    let request = model.chat().tool(weather()).user("weather?").build();
    let mut stream = model.stream(&request).await.unwrap();
    let (mut thought, mut said, mut finished) = (String::new(), String::new(), None);
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            Event::Reasoning(text) => thought.push_str(&text),
            Event::Text(text) => said.push_str(&text),
            Event::Done(response) => finished = Some(response),
            _ => {}
        }
    }

    assert_eq!(thought, "hm, where");
    assert_eq!(said, "let me look");
    let response = finished.unwrap();
    assert_eq!(response.stop(), &Stop::ToolUse);
    assert_eq!(response.usage().output, 3);
    let calls: Vec<(&str, &Value)> = response
        .tool_calls()
        .map(|call| (call.id(), call.input()))
        .collect();
    assert_eq!(
        calls,
        [
            ("call_1", &json!({ "location": "Tokyo" })),
            ("call_2", &json!({})),
        ]
    );
}

#[tokio::test]
async fn failed_answers_are_errors() {
    type Expected = fn(&Error) -> bool;
    let cases: [(&str, Expected); 4] = [
        ("busy", |error| matches!(error, Error::Overloaded)),
        ("overflow", |error| matches!(error, Error::ContextOverflow)),
        ("tampered", |error| matches!(error, Error::Malformed(_))),
        ("cut", |error| matches!(error, Error::Transport(_))),
    ];
    let (_server, model) = lumo(|body, exchange| {
        let asked = exchange.text(&body["messages"][0]["content"]);
        match asked.as_str() {
            "busy" => vec![
                r#"{"error":{"message":"high demand","type":"server_error","code":"rejected"}}"#
                    .to_owned(),
            ],
            "overflow" => {
                vec![r#"{"error":{"message":"","code":"context_length_exceeded"}}"#.to_owned()]
            }
            "tampered" => vec![
                delta(&json!({ "content": "bm90IGZvciB5b3UsIG5vdCBmb3IgeW91", "encrypted": true })),
                DONE.to_owned(),
            ],
            _ => vec![delta(
                &json!({ "content": exchange.seal("half"), "encrypted": true }),
            )],
        }
    });

    for (case, expected) in cases {
        let refused = model
            .send(&model.chat().user(case).build())
            .await
            .expect_err(case);
        assert!(expected(&refused), "{case}: {refused:?}");
    }
}

#[tokio::test]
async fn unsealable_content_is_never_sent() {
    let (server, model) = lumo(|_, _| Vec::new());
    for content in [
        Content::Image(Image::url("https://example.com/cat.png")),
        Content::Document(Document::pdf([0x25, 0x50])),
    ] {
        let request = model.chat().user(vec![content]).build();
        let refused = model.send(&request).await;
        assert!(
            matches!(refused, Err(Error::Unsupported { .. })),
            "{refused:?}"
        );
    }
    assert!(server.requests().is_empty());
}
