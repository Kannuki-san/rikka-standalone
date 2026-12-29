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
