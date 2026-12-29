use rikka_android_keyboard::{KeyCharacterMap, Layout, Meaning, Modifiers, key_code};

const A: i32 = 29;
const Q: i32 = 45;
const ENTER: i32 = 66;
const KEY_Q: u32 = 16;
const KEY_A: u32 = 30;
const KEY_2: u32 = 3;
const NONE: Modifiers = Modifiers(0);

const DEL: i32 = 67;
const ESCAPE: i32 = 111;

const CHARACTERS: &str = r"
type FULL

key A {
    label:                              'A'
    base:                               'a'
    shift, capslock:                    'A'
    shift+capslock:                     'a'
    ctrl, alt, meta:                    none
}

key ENTER {
    label:                              '\n'
    base:                               '\n'
}

key DEL {
    alt:                                fallback ESCAPE
}
";

fn keymap(keys: &[(u32, &str)]) -> String {
    let codes = keys
        .iter()
        .map(|(key, _)| format!("<K{key}> = {};\n", key + 8));
    let symbols = keys
        .iter()
        .map(|(key, symbols)| format!("key <K{key}> {{ [ {symbols} ] }};\n"));
    format!(
        r#"xkb_keymap {{
xkb_keycodes "k" {{ minimum = 8; maximum = 255; {} }};
xkb_types "t" {{
    type "ONE_LEVEL" {{ modifiers = none; level_name[Level1] = "Any"; }};
    type "TWO_LEVEL" {{ modifiers = Shift; map[Shift] = Level2;
        level_name[Level1] = "Base"; level_name[Level2] = "Shift"; }};
    type "ALPHABETIC" {{ modifiers = Shift + Lock; map[Shift] = Level2; map[Lock] = Level2;
        level_name[Level1] = "Base"; level_name[Level2] = "Caps"; }};
}};
xkb_compatibility "c" {{ }};
xkb_symbols "s" {{ {} }};
}};"#,
        codes.collect::<String>(),
        symbols.collect::<String>()
    )
}

fn french() -> Layout {
    let keys = [
        (1, "Escape"),
        (KEY_2, "eacute, 2"),
        (KEY_Q, "a, A"),
        (28, "Return"),
        (KEY_A, "q, Q"),
    ];
    Layout::parse(&keymap(&keys)).unwrap()
}

#[test]
fn reads_what_androids_keys_type() {
    let map = KeyCharacterMap::parse(CHARACTERS).unwrap();
    let both = Modifiers::SHIFT.and(Modifiers::CAPS_LOCK);
    let cases = [
        (A, NONE, Some('a')),
        (A, Modifiers::SHIFT, Some('A')),
        (A, both, Some('a')),
        (A, Modifiers(0x1000), None),
        (ENTER, NONE, Some('\n')),
        (Q, NONE, None),
    ];
    for (code, held, typed) in cases {
        assert_eq!(map.typed(code, held), typed, "{code} with {held:?}");
    }
    const ALT: Modifiers = Modifiers(0x02);
    assert_eq!(map.replacement(DEL, ALT), Some(ESCAPE));
    assert_eq!(map.replacement(DEL, NONE), None);
    assert_eq!(map.replacement(ENTER, NONE), None);
    assert_eq!(map.key_for('A'), Some((A, Modifiers::SHIFT)));
    assert_eq!(map.key_for('é'), None);
    assert!(KeyCharacterMap::parse("key A {\n base: 'a").is_err());
}

#[test]
fn keys_have_the_numbers_of_what_is_on_them() {
    let french = french();
    assert!(!french.is_made_up());
    assert_eq!(french.code(KEY_Q, 0), Some(A));
    assert_eq!(french.code(KEY_A, 0), Some(Q));
    assert_eq!(french.code(KEY_2, 0), key_code(KEY_2));

    let mut map = KeyCharacterMap::parse(CHARACTERS).unwrap();
    map.follow(&french, 0);
    let e = key_code(KEY_2).unwrap();
    assert_eq!(map.typed(e, NONE), Some('é'));
    assert_eq!(map.typed(e, Modifiers::SHIFT), Some('2'));
    assert_eq!(map.typed(Q, NONE), Some('q'));
}

#[test]
fn a_place_whose_number_is_taken_gets_another() {
    let keys = [(1, "Escape"), (KEY_Q, "eacute"), (KEY_A, "q, Q")];
    let layout = Layout::parse(&keymap(&keys)).unwrap();
    let (first, second) = (layout.code(KEY_Q, 0), layout.code(KEY_A, 0));
    assert_eq!(second, Some(Q));
    assert!(first.is_some_and(|code| code != Q));
}

#[test]
fn layouts_programs_make_up_are_told_by_what_is_on_their_keys() {
    let keys = [(1, "b"), (2, "U3042"), (3, "Return")];
    let layout = Layout::parse(&keymap(&keys)).unwrap();
    assert!(layout.is_made_up());
    let cases = [
        (1, Some(Meaning::Character('b'))),
        (2, Some(Meaning::Character('あ'))),
        (3, Some(Meaning::Key(ENTER))),
        (99, None),
    ];
    for (key, meaning) in cases {
        assert_eq!(layout.meaning(key, 0), meaning, "key {key}");
    }
}
