use rikka_nt_measures::scroll::{Bar, mask};

fn bar(least: i32, most: i32, page: i32, position: i32) -> Bar {
    Bar {
        least,
        most,
        page,
        position,
    }
}

#[test]
fn values_stay_within_each_other() {
    let cases = [
        (mask::ALL, bar(0, 99, 10, 95), bar(0, 99, 10, 90)),
        (mask::ALL, bar(0, 99, 200, 5), bar(0, 99, 100, 0)),
        (mask::POSITION, bar(5, 5, 5, 40), bar(0, 100, 0, 40)),
        (mask::RANGE, bar(50, 60, 0, 0), bar(50, 60, 0, 50)),
        (mask::RANGE, bar(9, 1, 0, 0), bar(0, 0, 0, 0)),
        (mask::RANGE, bar(i32::MIN, i32::MAX, 0, 0), bar(0, 0, 0, 0)),
        (mask::PAGE, bar(0, 0, -3, 0), bar(0, 100, 0, 0)),
    ];
    for (about, wanted, result) in cases {
        assert_eq!(Bar::default().changed(about, wanted), result, "{wanted:?}");
    }
}

#[test]
fn a_page_as_long_as_the_range_leaves_nothing_to_scroll() {
    assert!(bar(0, 9, 10, 0).is_idle());
    assert!(!bar(0, 9, 9, 0).is_idle());
    assert!(bar(3, 3, 0, 3).is_idle());
}

#[test]
fn the_thumb_goes_from_arrow_to_arrow() {
    let at = |position| bar(0, 99, 50, position).thumb(134, 17, 8);
    assert_eq!(at(0), Some((17, 67)));
    assert_eq!(at(50), Some((67, 117)));
    assert_eq!(bar(0, 9, 10, 0).thumb(134, 17, 8), None);
    assert_eq!(bar(0, 99, 1, 0).thumb(36, 17, 8), None);
}
