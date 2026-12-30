use rikka_test_nix::FakeNix;

const SCRIPT: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "FOLDER/args"
cat "FOLDER/stdout"
cat "FOLDER/stderr" >&2
exit "$(cat "FOLDER/status")"
"#;

pub(crate) struct Nix(FakeNix);

impl Nix {
    pub(crate) fn with_stdout(stdout: &[u8]) -> Nix {
        Nix::answering(stdout, b"", "0")
    }

    pub(crate) fn failing(stderr: &[u8]) -> Nix {
        Nix::answering(b"", stderr, "1")
    }

    fn answering(stdout: &[u8], stderr: &[u8], status: &str) -> Nix {
        let nix = FakeNix::install(SCRIPT);
        nix.write("stdout", stdout);
        nix.write("stderr", stderr);
        nix.write("status", status);
        Nix(nix)
    }

    pub(crate) fn arguments(&self) -> String {
        self.0.read("args").expect("nix was not run")
    }
}
