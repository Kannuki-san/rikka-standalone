use rikka_strict_zip::{Limits, Recovered};

use crate::support::{ENTRIES, MEDIA_TYPE, sample};

fn salvage(file: &[u8]) -> Recovered {
    rikka_strict_zip::salvage(file, &Limits::FORMAT)
}

#[test]
fn intact_entries_survive_a_lost_directory() {
    let file = sample();
    let cut = file.len() - 60;
    let recovered = salvage(&file[..cut]);
    for (name, bytes) in ENTRIES {
        assert_eq!(recovered.intact[name], bytes, "{name}");
    }
    assert!(recovered.lost.is_empty());
}

#[test]
fn directory_stands_in_for_a_damaged_header() {
    let mut file = sample();
    let header = file
        .windows(4)
        .rposition(|window| window == b"PK\x03\x04")
        .unwrap();
    file[header] = 0;
    let recovered = salvage(&file);
    assert_eq!(recovered.intact.len(), ENTRIES.len() + 1);
}

#[test]
fn damaged_entries_are_named() {
    let mut file = sample();
    let content = file
        .windows(3)
        .position(|window| window == b"{}\n")
        .unwrap();
    file[content] = b'[';
    let recovered = salvage(&file);
    assert_eq!(recovered.lost, ["model.json"]);
    assert_eq!(recovered.intact["body/a.bin"], [7; 300]);
}

#[test]
fn nothing_is_unpacked_beyond_the_limits() {
    let file = sample();
    let small = Limits {
        max_total_bytes: MEDIA_TYPE.len() as u64 + 10,
        ..Limits::FORMAT
    };
    let recovered = rikka_strict_zip::salvage(&file, &small);
    assert_eq!(recovered.lost, ["body/a.bin"]);
    assert_eq!(recovered.intact["model.json"], b"{}\n");

    let few = Limits {
        max_entries: 2,
        ..Limits::FORMAT
    };
    let recovered = rikka_strict_zip::salvage(&file, &few);
    assert_eq!(recovered.intact.len(), 2);
    assert_eq!(recovered.lost, ["body/a.bin", "body/empty.bin"]);
}
