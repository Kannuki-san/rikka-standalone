use rikka_nt_names::{ShortNames, is_short, short_name};

#[test]
fn some_names_are_short_already() {
    for name in ["README", "readme.txt", "a.b", "NTUSER.DAT", "~x-_1$.c"] {
        assert!(is_short(name), "{name}");
    }
    for name in [
        "Program Files",
        "a.b.c",
        ".git",
        "file.",
        "index.html",
        "a+b",
        "日本.txt",
        "ninechars",
    ] {
        assert!(!is_short(name), "{name}");
    }
}

#[test]
fn names_become_short_as_windows_does_it() {
    for (name, short) in [
        ("Program Files", "PROGRA~1"),
        ("index.html", "INDEX~1.HTM"),
        ("a long name.tar.gz", "ALONGN~1.GZ"),
        ("a+b", "A_B~1"),
        (".gitignore", "GITIGN~1"),
        ("file.", "FILE~1"),
        ("x y", "XYB510~1"),
    ] {
        assert_eq!(short_name(name, 1), short, "{name}");
    }
}

#[test]
fn names_nothing_of_can_be_used_get_a_checksum() {
    let short = short_name("日本語のファイル.txt", 1);
    assert_eq!(short.len(), "0000~1.TXT".len());
    assert!(short.ends_with("~1.TXT"));
    assert!(is_short(&short));
}

#[test]
fn names_that_begin_alike_are_numbered() {
    let names = [
        "Program Files",
        "Program Files (x86)",
        "ProgramData",
        "Program One",
        "Program Two",
    ];
    let mut given = ShortNames::default();
    given.give(&names, |short| short == "PROGRA~4");
    let found = names.map(|name| given.of(name).unwrap().as_str());
    assert_eq!(found[..3], ["PROGRA~1", "PROGRA~2", "PROGRA~3"]);
    for late in &found[3..] {
        assert!(late.starts_with("PR") && late.ends_with("~1"), "{late}");
        assert!(is_short(late), "{late}");
    }
    assert_ne!(found[3], found[4]);
}

#[test]
fn names_keep_what_they_got_while_others_go_and_come() {
    let mut given = ShortNames::default();
    given.give(&["long name one", "long name two"], |_| false);
    given.remove("long name one");
    assert_eq!(given.owner("LONGNA~1"), None);
    assert_eq!(given.owner("LONGNA~2").unwrap(), "long name two");
    given.give(&["long name three"], |_| false);
    assert_eq!(given.of("long name three").unwrap(), "LONGNA~1");
    given.retain(|name| name == "long name three");
    assert_eq!(given.of("long name two"), None);
    assert_eq!(given.owner("LONGNA~2"), None);
    assert_eq!(given.of("long name three").unwrap(), "LONGNA~1");
}
