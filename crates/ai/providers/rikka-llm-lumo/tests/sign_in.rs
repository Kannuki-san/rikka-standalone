use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rikka_llm_adapter::Credentials;
use rikka_llm_lumo::Invitation;
use rikka_test_proton::{Request, api, json_response, not_found};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn approved_sign_in_becomes_a_session() {
    let asked = Arc::new(AtomicUsize::new(0));
    let api = api(move |request: Request| match request.route() {
        ("GET", "/auth/v4/sessions/forks") => json_response(
            200,
            &json!({ "Code": 1000, "Selector": "selector-value", "UserCode": "ABCD1234" }),
        ),
        ("GET", "/auth/v4/sessions/forks/selector-value") => {
            match asked.fetch_add(1, Ordering::SeqCst) {
                0 => json_response(422, &json!({ "Code": 8002, "Error": "Invalid selector" })),
                _ => json_response(
                    200,
                    &json!({
                        "Code": 1000,
                        "UID": "uid-value",
                        "AccessToken": "access-value",
                        "RefreshToken": "refresh-value",
                        "Payload": "bm90IG5lZWRlZA==",
                    }),
                ),
            }
        }
        ("GET", "/core/v4/users") if request.bearer() == "access-value" => json_response(
            200,
            &json!({ "Code": 1000, "User": { "ID": "user-value", "Email": "somebody@proton.me" } }),
        ),
        _ => not_found(),
    })
    .await;

    let invitation = Invitation::reserve(api).await.unwrap();
    let (address, payload) = invitation.url().split_once("#payload=").unwrap();
    assert_eq!(
        address,
        "https://account.proton.me/desktop/login?app=lumo&pv=3"
    );
    assert!(payload.starts_with("0%3AABCD1234%3A"), "{payload}");
    assert!(
        payload.ends_with("%3D%3Alinux-pass"),
        "the client asks for a session of its own: {payload}"
    );

    let session = invitation.accepted().await.unwrap();
    assert_eq!(session.email(), "somebody@proton.me");
    let headers = session.headers().unwrap();
    assert_eq!(headers["x-pm-uid"], "uid-value");
    assert_eq!(headers["authorization"], "Bearer access-value");
    let logged = format!("{session:?}");
    for secret in ["uid-value", "access-value", "refresh-value"] {
        assert!(!logged.contains(secret));
    }
}
