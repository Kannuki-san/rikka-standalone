use rikka_nt_measures::cover::Cover;
use rikka_nt_measures::geometry::Rect;

const CLIENT: Rect = Rect {
    left: 10,
    top: 50,
    right: 1290,
    bottom: 710,
};

#[test]
fn a_picture_of_the_whole_client_area_leaves_nothing_else() {
    let mut cover = Cover::default();
    let whole = Rect::new(0, 0, 1280, 660);
    assert_eq!(cover.present(CLIENT, whole), None);
    assert_eq!(cover.present(CLIENT, Rect::new(-5, -5, 2000, 2000)), None);
}

#[test]
fn pictures_beside_each_other_show_together() {
    let mut cover = Cover::default();
    let (left, right) = (Rect::new(0, 0, 100, 80), Rect::new(100, 0, 300, 80));
    assert_eq!(cover.present(CLIENT, left), Some(left));
    assert_eq!(cover.present(CLIENT, right), Some(Rect::new(0, 0, 300, 80)));
    assert_eq!(cover.present(CLIENT, left), Some(Rect::new(0, 0, 300, 80)));
}

#[test]
fn what_is_painted_over_an_old_picture_shows_instead() {
    let mut cover = Cover::default();
    let (old, new) = (Rect::new(259, 27, 1015, 451), Rect::new(375, 25, 1163, 469));
    assert_eq!(cover.present(CLIENT, old), Some(old));
    cover.paint(&Rect::new(259, 25, 1280, 469).offset(CLIENT.origin()));
    assert_eq!(cover.present(CLIENT, new), Some(new));
}

#[test]
fn a_picture_shows_over_what_was_painted_before_it() {
    let mut cover = Cover::default();
    let area = Rect::new(20, 20, 220, 120);
    cover.present(CLIENT, area);
    cover.paint(&Rect::new(20, 20, 220, 60).offset(CLIENT.origin()));
    assert_eq!(cover.present(CLIENT, area), Some(area));
}

#[test]
fn a_client_area_of_a_new_size_forgets_its_pictures() {
    let mut cover = Cover::default();
    cover.present(CLIENT, Rect::new(0, 0, 600, 600));
    let smaller = Rect::new(10, 50, 510, 450);
    let area = Rect::new(100, 100, 300, 200);
    assert_eq!(cover.present(smaller, area), Some(area));
}
