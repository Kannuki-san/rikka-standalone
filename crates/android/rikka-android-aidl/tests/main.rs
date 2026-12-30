use std::collections::BTreeMap;

use rikka_android_aidl::{Definitions, Error};

fn generate(files: &[&str], known: &[(&str, &str)]) -> String {
    let mut definitions = Definitions::default();
    for file in files {
        definitions.add(file).unwrap();
    }
    let known: BTreeMap<_, _> = known.iter().copied().collect();
    definitions.generate(&known)
}

#[test]
fn methods_are_numbered_and_typed() {
    let code = generate(
        &[
            "package android.os;\nimport android.content.Intent;\n/** Text */\n\
           interface IThing {\n  @Nullable String getName(int id, in @nullable String[] all);\n\
           oneway void onDone(IBinder token, in Intent intent, out int[] sizes);\n\
           long explicit(in List<String> names, IOther other) = 41; }",
        ],
        &[("android.content.Intent", "crate::Intent")],
    );
    for expected in [
        "fn get_name(&self, caller: ::rikka_android_binder::Caller, id: i32, all: Vec<String>) \
         -> ::rikka_android_binder::Result<Option<String>>",
        "fn on_done(&self, caller: ::rikka_android_binder::Caller, \
         token: Option<::rikka_android_binder::Binder>, intent: Option<crate::Intent>, \
         sizes: usize) -> ::rikka_android_binder::Result<Vec<i32>>",
        "names: Vec<String>, other: Option<::rikka_android_binder::Binder>",
        "42 => Some(\"explicit\")",
        "pub mod android {\npub mod os {",
    ] {
        assert!(code.contains(expected), "{expected}\n{code}");
    }
}

#[test]
fn methods_with_unknown_types_get_their_parcel() {
    let code = generate(
        &[
            "package a;\nimport a.Strange;\ninterface IThing { void take(in Strange it); }\n\
           parcelable Holder { Strange it; }",
        ],
        &[],
    );
    assert!(code.contains("fn take(&self, caller: ::rikka_android_binder::Caller, data: &mut"));
    assert!(!code.contains("struct Holder"));
}

#[test]
fn unanswered_lists_of_unknown_types_are_empty() {
    let code = generate(
        &["package a;\nimport a.Strange;\ninterface IThing { List<Strange> all(); }"],
        &[],
    );
    assert!(code.contains("\"all\"); answer.i32(0); Ok(())"), "{code}");
}

#[test]
fn constants_and_enumerations_keep_their_values() {
    let code = generate(
        &[
            "package a;\ninterface I { const int FLAG = 1 << 3; const int ALL = FLAG | 0xFFFFFFFF;\n\
           const String NAME = \"x\"; const long BIG = 5L; }\n\
           @Backing(type=\"int\") enum Mode { FIRST, second = 0x10, THIRD, BOTH = FIRST | second }",
        ],
        &[],
    );
    for expected in [
        "pub const FLAG: i32 = 1<<3;",
        "pub const ALL: i32 = FLAG|-1;",
        "pub const NAME: &str = \"x\";",
        "pub const BIG: i64 = 5;",
        "pub struct Mode(pub i32);",
        "pub const FIRST: Self = Self(0);",
        "pub const SECOND: Self = Self((16));",
        "pub const THIRD: Self = Self(Self::SECOND.0 + 1);",
        "pub const BOTH: Self = Self((Self::FIRST.0|Self::SECOND.0));",
    ] {
        assert!(code.contains(expected), "{expected}\n{code}");
    }
}

#[test]
fn nested_types_are_found_from_inside() {
    let code = generate(
        &[
            "package a.b;\nparcelable Outer { parcelable Inner { int[] sizes; } Inner[] inner;\n\
           @Backing(type=\"byte\") enum Kind { NONE } Kind kind = Kind.NONE; }",
            "package c;\nimport a.b.Outer;\nunion Either { Outer.Inner one; byte[] two; }",
        ],
        &[],
    );
    for expected in [
        "pub inner: Vec<crate::a::b::outer::Inner>,",
        "pub kind: crate::a::b::outer::Kind,",
        "One(Option<crate::a::b::outer::Inner>),",
        "Two(Option<Vec<u8>>),",
    ] {
        assert!(code.contains(expected), "{expected}\n{code}");
    }
}

#[test]
fn errors_name_the_line() {
    let error = Definitions::default().add("package a;\ninterface IThing {\n int = 3;\n}");
    assert!(
        matches!(error, Err(Error::Unexpected { line: 3, .. })),
        "{error:?}"
    );
    assert!(matches!(
        Definitions::default().add("interface IThing {"),
        Err(Error::End)
    ));
}
