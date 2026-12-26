use rikka_nt_nvapi::Chip;

#[test]
fn chips_have_the_numbers_of_their_names() {
    let cases = [
        ("GK104", 0xe0, 4),
        ("GK110", 0xf0, 0),
        ("GM107", 0x110, 7),
        ("GM204", 0x120, 4),
        ("GP102", 0x130, 2),
        ("TU106", 0x160, 6),
        ("TU116", 0x160, 8),
        ("TU117M", 0x160, 7),
        ("GA102 [GeForce RTX 3080]", 0x170, 2),
        ("AD107 [GeForce RTX 4060]", 0x190, 7),
        ("GB203", 0x1b0, 3),
    ];
    for (name, architecture, implementation) in cases {
        let chip = Chip {
            architecture,
            implementation,
        };
        assert_eq!(Chip::named(name), Some(chip), "{name}");
    }
}

#[test]
fn other_names_are_no_chips() {
    for name in ["", "AD", "AD1", "Navi 31", "GeForce", "é107"] {
        assert_eq!(Chip::named(name), None, "{name}");
    }
}
