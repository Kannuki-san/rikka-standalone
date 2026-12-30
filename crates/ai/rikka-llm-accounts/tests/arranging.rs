use rikka_llm::{Effort, ModelInfo};
use rikka_llm_accounts::{
    Account, AccountId, Backend, Brand, Endpoint, EndpointCredentials, Llm, ModelOptions,
    Selection, Wire,
};

use crate::support::{Desk, backend, listing};

fn endpoint(llm: &mut Llm, name: &str, address: &str, models: &[&str]) -> AccountId {
    let account = llm.add_endpoint(
        name,
        Endpoint::new(address, Wire::Completions).expect("address should be accepted"),
        EndpointCredentials::default(),
    );
    for id in models {
        llm.add_model(account, ModelInfo::new(*id, *id, 200_000, 32_000));
    }
    account
}

fn labels(options: &ModelOptions) -> Vec<&str> {
    options.groups().iter().map(|group| group.label()).collect()
}

fn offered(options: &ModelOptions, group: usize) -> Vec<&str> {
    options.options()[options.groups()[group].models()]
        .iter()
        .map(|option| option.id())
        .collect()
}

#[test]
fn moved_accounts_and_models_keep_their_places() {
    let desk = Desk::fresh();
    let Some(mut llm) = desk.load() else {
        return;
    };
    let first = endpoint(&mut llm, "First", "https://a.example/v1", &["a", "b", "c"]);
    let second = endpoint(&mut llm, "Second", "https://b.example/v1", &["d"]);
    let third = endpoint(&mut llm, "Third", "https://c.example/v1", &["e"]);

    llm.move_account(third, Some(first));
    llm.move_account(first, None);
    llm.move_model(first, "c", Some("a"));
    llm.move_model(first, "a", None);
    let fourth = endpoint(&mut llm, "Fourth", "https://d.example/v1", &["f"]);

    let read = desk.load().expect("the keyring kept running");
    let options = ModelOptions::new(&read, None);
    assert_eq!(labels(&options), ["Third", "Second", "First", "Fourth"]);
    assert_eq!(offered(&options, 2), ["c", "b", "a"]);
    assert_eq!(options.group_of(second), Some(1));
    assert_eq!(options.group_of(fourth), Some(3));
}

#[test]
fn hidden_models_leave_the_options_but_stay_selected() {
    let desk = Desk::fresh();
    let Some(mut llm) = desk.load() else {
        return;
    };
    llm.set_api_key(backend("anthropic").into(), "notarealkey");
    desk.write_settings(&listing(&[("anthropic", &[("a", false), ("b", false)])]));
    let mut llm = desk.load().expect("the keyring kept running");
    let account = backend("anthropic").into();
    let selection = Selection::new(account, "a", Effort::High);
    llm.show_model(account, "a", false);

    let mut llm = desk.load().expect("the keyring kept running");
    let options = ModelOptions::new(&llm, Some(&selection));
    assert_eq!(offered(&options, 0), ["b"]);
    assert_eq!(options.selected().map(|option| option.id()), Some("a"));
    assert_eq!(options.selected_index(), None);
    assert_eq!(options.selected_group(), Some(0));

    llm.show_model(account, "b", false);
    assert!(
        ModelOptions::new(&llm, Some(&selection))
            .groups()
            .is_empty()
    );
}

#[test]
fn reordering_and_signing_in_keep_the_default_account() {
    let desk = Desk::fresh();
    let Some(mut llm) = desk.load() else {
        return;
    };
    let first = endpoint(&mut llm, "First", "https://a.example/v1", &["a"]);
    let second = endpoint(&mut llm, "Second", "https://b.example/v1", &["b"]);
    llm.move_account(second, Some(first));
    llm.set_api_key(backend("anthropic").into(), "notarealkey");

    let read = desk.load().expect("the keyring kept running");
    assert_eq!(read.selected_account().map(Account::id), Some(first));
    let ready: Vec<&str> = read.ready().map(Account::label).collect();
    assert_eq!(ready, ["Second", "First", "Anthropic"]);
}

#[test]
fn a_new_listing_keeps_the_arrangement() {
    let desk = Desk::fresh();
    if desk.load().is_none() {
        return;
    }
    let arranged = "[[backends]]\nbackend = \"claude-code\"\norder = [\"haiku\", \"opus\"]\n\
                    hidden = [\"opus\"]\n\n";
    let listed = listing(&[(
        "claude-code",
        &[
            ("newest", false),
            ("oldest", true),
            ("opus", false),
            ("haiku", false),
        ],
    )]);
    desk.write_settings(&format!("{arranged}{listed}"));

    let mut llm = desk.load().expect("the keyring kept running");
    assert_eq!(claude_models(&llm), ["newest", "haiku"]);

    let claude = backend("claude-code").into();
    llm.show_model(claude, "opus", true);
    llm.move_model(claude, "newest", None);
    let read = desk.load().expect("the keyring kept running");
    assert_eq!(claude_models(&read), ["haiku", "opus", "newest"]);
}

fn claude_models(llm: &Llm) -> Vec<&str> {
    llm.account(backend("claude-code").into())
        .expect("every backend should have an account")
        .shown_models()
        .map(ModelInfo::id)
        .collect()
}

#[test]
fn brands_are_known_by_backend_and_address() {
    for backend in Backend::all() {
        assert!(
            Brand::of_backend(backend).is_some(),
            "{} has no brand",
            backend.id()
        );
    }
    let cases = [
        ("https://ai-gateway.vercel.sh/v1", Some(Brand::Vercel)),
        ("https://api.openai.com/v1", Some(Brand::OpenAi)),
        ("http://localhost:11434/v1", Some(Brand::Ollama)),
        ("http://192.168.0.4:1234/v1", Some(Brand::LmStudio)),
        ("https://notopenai.com/v1", None),
        ("https://openai.com.example/v1", None),
    ];
    for (address, brand) in cases {
        let endpoint =
            Endpoint::new(address, Wire::Completions).expect("address should be accepted");
        assert_eq!(Brand::of_endpoint(&endpoint), brand, "{address}");
    }
    let desk = Desk::fresh();
    let Some(mut llm) = desk.load() else {
        return;
    };
    let id = endpoint(&mut llm, "Mine", "https://openrouter.ai/api/v1", &[]);
    assert_eq!(
        llm.account(id).and_then(Account::brand),
        Some(Brand::OpenRouter)
    );
}
