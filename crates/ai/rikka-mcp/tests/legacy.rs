use rikka_mcp::Failure;
use rikka_mcp::protocol::{Revision, Tool};
use serde_json::json;

use crate::support::{Fixture, PATIENCE, Raw, client, modern_meta, serve};

#[tokio::test(flavor = "multi_thread")]
async fn initialize_serves_legacy_client() {
    let (fixture, _) = Fixture::new();
    let mut raw = Raw::new(serve(fixture.clone()));

    let greeted = raw
        .ask(json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "old", "version": "1" },
            },
        }))
        .await;
    assert_eq!(greeted["result"]["protocolVersion"], json!("2025-06-18"));
    assert_eq!(greeted["result"]["serverInfo"]["title"], json!("Fixture"));
    assert_eq!(
        greeted["result"]["capabilities"]["tools"]["listChanged"],
        json!(true)
    );
    assert!(greeted["result"].get("resultType").is_none());

    raw.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .await;
    let listed = raw
        .ask(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    assert_eq!(listed["result"]["tools"][0]["name"], json!("say"));

    fixture.change();
    let changed = raw.next().await;
    assert_eq!(changed["method"], json!("notifications/tools/list_changed"));
}

#[tokio::test(flavor = "multi_thread")]
async fn list_without_end_is_given_up() {
    let (near, far) = tokio::io::duplex(1 << 16);
    let mut server = Raw::new(far);
    let (client, _notes) = client(near);
    tokio::spawn(async move {
        loop {
            let asked = server.next().await;
            server
                .send(json!({
                    "jsonrpc": "2.0", "id": asked["id"],
                    "result": { "tools": [], "nextCursor": "again" },
                }))
                .await;
        }
    });

    let listed = tokio::time::timeout(PATIENCE, client.list_all::<Tool>()).await;
    assert!(
        matches!(listed, Ok(Err(Failure::EndlessList))),
        "{listed:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn call_that_reuses_a_running_id_never_starts() {
    let (fixture, stopped) = Fixture::new();
    let mut raw = Raw::new(serve(fixture));
    let call = |tool: &str| {
        json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": { "name": tool, "_meta": modern_meta() },
        })
    };
    raw.send(call("idle")).await;
    let refused = raw.ask(call("wait")).await;
    assert_eq!(refused["error"]["code"], json!(-32600));
    drop(raw);

    let ran = tokio::time::timeout(PATIENCE, stopped).await;
    assert!(
        matches!(ran, Ok(Err(_))),
        "the refused call was started: {ran:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn negotiation_falls_back_to_initialize() {
    let (near, far) = tokio::io::duplex(1 << 16);
    let mut server = Raw::new(far);
    let (client, _notes) = client(near);

    let serving = tokio::spawn(async move {
        let probe = server.next().await;
        assert_eq!(probe["method"], json!("server/discover"));
        server
            .send(json!({
                "jsonrpc": "2.0", "id": probe["id"],
                "error": { "code": -32601, "message": "Method not found" },
            }))
            .await;
        let greeting = server.next().await;
        assert_eq!(greeting["method"], json!("initialize"));
        assert_eq!(greeting["params"]["protocolVersion"], json!("2025-11-25"));
        server
            .send(json!({
                "jsonrpc": "2.0", "id": greeting["id"],
                "result": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "old", "version": "1" },
                },
            }))
            .await;
        assert_eq!(
            server.next().await["method"],
            json!("notifications/initialized")
        );
        let listing = server.next().await;
        assert!(listing["params"].get("_meta").is_none(), "{listing}");
        server
            .send(json!({ "jsonrpc": "2.0", "id": listing["id"], "result": { "tools": [] } }))
            .await;
    });

    let greeting = client
        .negotiate(crate::support::PATIENCE)
        .await
        .expect("the legacy server should be greeted");
    assert_eq!(greeting.revision, Revision::V2025_03_26);
    let tools: Vec<Tool> = client.list_all().await.expect("tools should be listed");
    assert!(tools.is_empty());
    serving.await.expect("the fake server should finish");
}
