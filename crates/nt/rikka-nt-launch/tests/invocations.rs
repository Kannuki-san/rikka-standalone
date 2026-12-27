use rikka_nt_launch::{Component, Invocation, Tool};

#[test]
fn arguments_stand_for_what_to_run() {
    let words =
        |words: &[&str]| -> Vec<String> { words.iter().map(|word| (*word).to_owned()).collect() };
    let known = [
        Invocation::Program {
            id: "game".to_owned(),
            arguments: words(&["--file", "a b"]),
        },
        Invocation::File {
            path: "/tmp/setup.exe".into(),
            arguments: words(&["/quiet"]),
        },
        Invocation::Command("\"C:\\a b\\x.exe\" /u".to_owned()),
        Invocation::Link("game://sign-in/a b".to_owned()),
        Invocation::Tool(Tool::RegistryEditor),
        Invocation::Component(Component::named("directx").unwrap()),
        Invocation::Startup,
        Invocation::Prepare,
    ];
    for invocation in known {
        assert_eq!(
            Invocation::parse(&invocation.to_arguments()),
            Some(invocation)
        );
    }
    let dropped = Invocation::parse(&words(&["/tmp/setup.exe", "/quiet"]));
    assert!(matches!(dropped, Some(Invocation::File { arguments, .. }) if arguments == ["/quiet"]));
    for damaged in [
        &["--program"][..],
        &["--tool", "calculator"],
        &["--component", "directx-13"],
        &["--file", "--startup"],
        &[],
    ] {
        assert_eq!(Invocation::parse(&words(damaged)), None, "{damaged:?}");
    }
}
