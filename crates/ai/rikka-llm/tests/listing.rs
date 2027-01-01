use rikka_llm::wire::{Transport, endpoint, lineup, listing};
use rikka_llm::{Effort, ModelInfo};
use rikka_net::HeaderMap;
use rikka_test_llm::{Reply, Server};
use serde_json::json;

#[tokio::test]
async fn lumo_models_keep_what_the_api_reports() {
    let server = Server::routed(|_| {
        Reply::json(
            200,
            &json!({ "object": "list", "data": [
                { "id": "lumo-lite", "name": "Lumo Lite", "max_context_length": 262_144,
                  "capabilities": { "completion_chat": true, "vision": true }, "deprecation": null },
                { "id": "apertus-15", "name": "Apertus 1.5", "max_context_length": 131_072,
                  "capabilities": { "completion_chat": true, "vision": false } },
                { "id": "lumo-old", "name": "Lumo Old", "max_context_length": 131_072,
                  "deprecation": "2026-01-01" },
                { "id": "lumo-gone", "max_context_length": 131_072, "archived": true },
                { "id": "lumo-voice", "max_context_length": 131_072,
                  "capabilities": { "completion_chat": false } },
            ] }),
        )
    });
    let transport = Transport::new(endpoint(server.url()).unwrap(), HeaderMap::new()).unwrap();
    let models = lineup(listing::lumo::models(&transport).await.unwrap());

    let ids: Vec<&str> = models.iter().map(ModelInfo::id).collect();
    assert_eq!(ids, ["lumo-lite", "apertus-15", "lumo-old"]);
    assert_eq!(models[0].name(), "Lumo Lite");
    assert_eq!(models[0].context(), 262_144);
    assert!(models[0].vision() && !models[1].vision());
    assert_eq!(
        models[0].efforts(),
        [Effort::Off, Effort::Medium, Effort::High, Effort::Max]
    );
    assert!(models[1].efforts().is_empty());
    assert!(models[2].is_superseded());
}

async fn cloud_code_lineup(listing: serde_json::Value) -> Vec<(String, String, Vec<Effort>)> {
    let server = Server::routed(move |_| Reply::json(200, &listing));
    let transport = Transport::new(endpoint(server.url()).unwrap(), HeaderMap::new()).unwrap();
    let listed = listing::cloud_code::models(&transport, "projects/42", &HeaderMap::new())
        .await
        .unwrap();
    assert_eq!(server.last(), json!({ "project": "projects/42" }));
    lineup(listed)
        .into_iter()
        .map(|model| {
            (
                model.id().to_owned(),
                model.name().to_owned(),
                model.efforts().to_vec(),
            )
        })
        .collect()
}

fn told(id: &str, name: &str, efforts: &[Effort]) -> (String, String, Vec<Effort>) {
    (id.to_owned(), name.to_owned(), efforts.to_vec())
}

#[tokio::test]
async fn cloud_code_variants_fold_into_the_agent_lineup() {
    let model = |name: &str| json!({ "displayName": name, "maxTokens": 1_048_576 });
    let leveled = |name: &str, level: serde_json::Value| json!({ "displayName": name, "maxTokens": 1_048_576, "thinkingLevel": level });
    let lineup = cloud_code_lineup(json!({
        "models": {
            "gemini-4-hydrogen-low": leveled("Gemini 4 Hydrogen (Low)", json!(1)),
            "gemini-4-hydrogen-xhigh": leveled("Gemini 4 Hydrogen (XHigh)", json!("XHIGH")),
            "gemini-4-neon-low": model("Gemini 4 Neon (Low)"),
            "gemini-4-neon-high": model("Gemini 4 Neon (High)"),
            "gpt-oss-120b-medium": model("GPT-OSS 120B (Medium)"),
            "gemini-3-flash": model("Gemini 3 Flash"),
            "gemini-4-off": { "displayName": "Off", "maxTokens": 1, "disabled": true }
        },
        "groupedModels": {
            "gemini-4-neon": { "supportedThinkingLevels": [
                { "thinkingSuffix": "low" }, { "thinkingSuffix": "high" }
            ]}
        },
        "agentModelSorts": [{ "groups": [{ "modelIds": [
            "gemini-4-hydrogen-xhigh",
            "gemini-4-hydrogen-low",
            "gemini-4-neon-low",
            "gemini-4-neon-high",
            "gpt-oss-120b-medium",
            "gemini-4-off",
            "gemini-9-gone-high"
        ]}]}]
    }))
    .await;

    assert_eq!(
        lineup,
        [
            told(
                "gemini-4-hydrogen",
                "Gemini 4 Hydrogen",
                &[Effort::Low, Effort::XHigh]
            ),
            told(
                "gemini-4-neon",
                "Gemini 4 Neon",
                &[Effort::Low, Effort::High]
            ),
            told("gpt-oss-120b-medium", "GPT-OSS 120B (Medium)", &[]),
        ]
    );
}

#[tokio::test]
async fn cloud_code_without_a_lineup_keeps_named_public_models() {
    let lineup = cloud_code_lineup(json!({ "models": {
        "gemini-3-flash": { "displayName": "Gemini 3 Flash", "maxTokens": 1_048_576 },
        "chat_20706": { "displayName": "Chat", "maxTokens": 16_384, "isInternal": true },
        "tab_flash_lite_preview": { "maxTokens": 16_384 }
    }}))
    .await;

    assert_eq!(lineup, [told("gemini-3-flash", "Gemini 3 Flash", &[])]);
}
