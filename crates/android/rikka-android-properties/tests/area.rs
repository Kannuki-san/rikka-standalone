use std::fs::File;

use rikka_android_properties::{Area, Error, VALUE_LIMIT};

const LEN: usize = 64 * 1024;

fn area() -> (File, Area) {
    let file = tempfile::tempfile().unwrap();
    let area = Area::create(&file, LEN).unwrap();
    (file, area)
}

#[test]
fn values_are_found_by_name() {
    let (_, mut area) = area();
    let values = [
        ("ro.build.version.sdk", "37"),
        ("ro.build.version", "nested"),
        ("ro.build.version.release", "17"),
        ("persist.sys.locale", "ja-JP"),
        ("empty", ""),
    ];
    for (name, value) in values {
        area.set(name, value).unwrap();
    }
    for (name, value) in values {
        assert_eq!(area.get(name).as_deref(), Some(value), "{name}");
    }
    assert_eq!(area.get("ro.build"), None);
    assert_eq!(area.get("ro.build.version.sdk.more"), None);
}

#[test]
fn changed_value_keeps_nothing_of_old_one() {
    let (_, mut area) = area();
    area.set("sys.state", "a rather long state").unwrap();
    area.set("sys.state", "short").unwrap();
    assert_eq!(area.get("sys.state").as_deref(), Some("short"));
}

#[test]
fn read_only_properties_are_set_once_and_may_be_long() {
    let (_, mut area) = area();
    let long = "x".repeat(VALUE_LIMIT * 3);
    area.set("ro.long", &long).unwrap();
    assert_eq!(area.get("ro.long"), Some(long.clone()));
    assert!(matches!(area.set("ro.long", "y"), Err(Error::ReadOnly(_))));
    assert!(matches!(area.set("sys.long", &long), Err(Error::Value(_))));
}

#[test]
fn invalid_names_are_refused() {
    let (_, mut area) = area();
    for name in ["", ".", "a.", ".a", "a..b"] {
        assert!(matches!(area.set(name, "1"), Err(Error::Name)), "{name:?}");
    }
}

#[test]
fn layout_is_what_bionic_reads() {
    let (file, mut area) = area();
    area.set("ab", "xyz").unwrap();
    let mut bytes = vec![0; LEN];
    std::os::unix::fs::FileExt::read_exact_at(&file, &mut bytes, 0).unwrap();
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(&bytes[8..12], b"PROP");
    assert_eq!(word(12), 0xfc6e_d0ab);
    assert_eq!(word(4), 1);
    let data = 128;
    let node = data + word(data + 16);
    assert_eq!(node, data + 20 + 92);
    assert_eq!(
        (word(node), &bytes[node + 20..node + 23]),
        (2, &b"ab\0"[..])
    );
    let property = data + word(node + 4);
    assert_eq!(word(property), 3 << 24);
    assert_eq!(&bytes[property + 4..property + 8], b"xyz\0");
    assert_eq!(&bytes[property + 96..property + 99], b"ab\0");
}

#[test]
fn full_area_refuses_more() {
    let file = tempfile::tempfile().unwrap();
    let mut area = Area::create(&file, 512).unwrap();
    let refused = (0..64).find_map(|index| area.set(&format!("name{index}"), "1").err());
    assert!(matches!(refused, Some(Error::Full)));
}
