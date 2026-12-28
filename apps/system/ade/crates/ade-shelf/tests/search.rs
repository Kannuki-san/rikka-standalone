use ade_shelf::matching;

const TITLES: [&str; 4] = [
    "Fix the lock screen",
    "数式の表示を直す",
    "Lock file is stale",
    "",
];

#[test]
fn a_blank_query_keeps_every_row_in_order() {
    assert_eq!(matching(TITLES, ""), [0, 1, 2, 3]);
    assert_eq!(matching(TITLES, "  "), [0, 1, 2, 3]);
}

#[test]
fn only_matching_titles_are_found() {
    let mut found = matching(TITLES, "lock");
    found.sort_unstable();

    assert_eq!(found, [0, 2]);
    assert_eq!(matching(TITLES, "数式"), [1]);
    assert!(matching(TITLES, "wayland").is_empty());
}
