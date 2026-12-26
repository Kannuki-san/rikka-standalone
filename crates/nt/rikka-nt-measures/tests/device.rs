use rikka_nt_measures::device::{INFO_WORDS, capability, everything, micrometres, strips};

fn paper() -> [i32; INFO_WORDS] {
    let mut info = [0; INFO_WORDS];
    info[1] = 2;
    (info[2], info[3]) = (-203_200, 279);
    (info[4], info[5]) = (4800, 6600);
    (info[10], info[11]) = (600, 600);
    (info[22], info[23]) = (50, 60);
    (info[24], info[25]) = (4900, 6720);
    info
}

#[test]
fn capabilities_are_those_the_driver_gave() {
    let info = paper();
    let cases = [
        (2, 2),
        (4, 203),
        (6, 279),
        (8, 4800),
        (90, 600),
        (110, 4900),
        (113, 60),
        (9999, 0),
    ];
    for (index, wanted) in cases {
        assert_eq!(capability(&info, index), wanted, "{index}");
    }
    assert_eq!(micrometres(&info), [203_200, 279_000]);
}

#[test]
fn everything_is_where_programs_look_for_it() {
    let all = everything([1000, 2000], |index| index as i32 + 5000);
    let places = [
        (0x04, 5002),
        (0x08, 5004),
        (0x10, 1000),
        (0x14, 2000),
        (0x20, 5012),
        (0x64, 5034),
        (0x68, 5116),
        (0x78, 0),
        (0x88, 5120),
        (0x8c, 5121),
    ];
    for (offset, wanted) in places {
        assert_eq!(all[offset / 4], wanted, "{offset:#x}");
    }
}

#[test]
fn blank_rows_are_not_handed_over() {
    assert_eq!(strips(100, 10, |_| true), []);
    assert_eq!(strips(25, 10, |_| false), [(0, 10), (10, 20), (20, 25)]);
    let is_blank = |row| !matches!(row, 3 | 5 | 40);
    assert_eq!(strips(100, 10, is_blank), [(3, 6), (40, 41)]);
}
