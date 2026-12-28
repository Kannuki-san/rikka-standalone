use rikka_nt_measures::color::Adjustment;

#[test]
fn the_usual_adjustment_changes_nothing() {
    let usual = Adjustment::default();
    assert!(usual.is_valid() && usual.is_usual());
    for color in [[0, 0, 0], [255, 255, 255], [12, 130, 250]] {
        assert_eq!(usual.apply(color), color);
    }
}

#[test]
fn each_value_does_what_it_is_for() {
    let usual = Adjustment::default();
    let negative = Adjustment { flags: 1, ..usual };
    assert_eq!(negative.apply([0, 100, 255]), [255, 155, 0]);
    let grey = Adjustment {
        colorfulness: -100,
        ..usual
    };
    let [red, green, blue] = grey.apply([255, 0, 0]);
    assert!(red == green && green == blue && red == 76);
    let bright = Adjustment {
        brightness: 100,
        ..usual
    };
    assert_eq!(bright.apply([0, 128, 255]), [128, 255, 255]);
    let dark = Adjustment {
        gamma: [20_000; 3],
        ..usual
    };
    assert_eq!(dark.apply([128, 0, 255]), [64, 0, 255]);
    let stretched = Adjustment {
        black: 4_000,
        white: 6_000,
        ..usual
    };
    assert_eq!(stretched.apply([102, 153, 128]), [0, 255, 130]);
    let red = Adjustment { tint: 100, ..usual };
    assert_eq!(red.apply([0, 255, 0]), [128, 128, 0]);
}

#[test]
fn values_out_of_bounds_are_refused() {
    let usual = Adjustment::default();
    let cases = [
        Adjustment { len: 20, ..usual },
        Adjustment { flags: 4, ..usual },
        Adjustment {
            gamma: [10_000, 100, 10_000],
            ..usual
        },
        Adjustment {
            black: 5_000,
            ..usual
        },
        Adjustment {
            contrast: 101,
            ..usual
        },
    ];
    for case in cases {
        assert!(!case.is_valid(), "{case:?}");
    }
}
