use ade_shelf::{Excerpt, Extent};

#[test]
fn a_short_list_is_shown_whole() {
    for count in [0, 1, 10] {
        let excerpt = Excerpt::of(count, Extent::Few, |_| false);
        assert_eq!(excerpt.shown(), (0..count).collect::<Vec<usize>>());
        assert_eq!(excerpt.hidden(), 0);
    }
}

#[test]
fn a_long_list_grows_with_its_extent() {
    let few = Excerpt::of(221, Extent::Few, |_| false);
    let more = Excerpt::of(221, Extent::More, |_| false);

    assert!(few.shown().len() < more.shown().len());
    for excerpt in [few, more] {
        assert_eq!(excerpt.shown().len() + excerpt.hidden(), 221);
        assert_eq!(excerpt.shown().first(), Some(&0));
    }
}

#[test]
fn a_kept_row_beyond_the_limit_stays_in_list_order() {
    let excerpt = Excerpt::of(221, Extent::Few, |row| row == 2 || row == 90 || row == 220);

    assert_eq!(excerpt.shown(), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 90, 220]);
    assert_eq!(excerpt.hidden(), 209);
}

#[test]
fn nothing_is_hidden_once_every_late_row_is_kept() {
    let excerpt = Excerpt::of(13, Extent::Few, |row| row >= 10);

    assert_eq!(excerpt.shown().len(), 13);
    assert_eq!(excerpt.hidden(), 0);
}
