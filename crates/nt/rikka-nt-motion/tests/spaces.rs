use rikka_nt_motion::{Space, Way};

use crate::assert_near;

#[test]
fn ways_lead_back() {
    let space = Space::scaled([2.0, 3.0, 1.0], [5.0, 5.0, 0.0])
        .then(&Space::turned(0.7, [1.0, 2.0, 3.0], [1.0, 2.0, 0.0]))
        .then(&Space::offset([10.0, -4.0, 2.0]));
    let same = space.then(&space.inverted().unwrap());
    for (found, expected) in same.0.iter().zip(Space::NONE.0) {
        assert_near(*found, expected);
    }
    assert_eq!(Space::scaled([1.0, 0.0, 1.0], [0.0; 3]).inverted(), None);
}

#[test]
fn turns_clockwise_around_a_center() {
    let way = Space::turned_flat(90.0, [10.0, 10.0]).plane();
    let [x, y] = way.apply_to_point([20.0, 10.0]).unwrap();
    assert_near(x, 10.0);
    assert_near(y, 20.0);
}

#[test]
fn bounds_only_what_lies_before_the_eye() {
    let way = Way([1.0, 0.0, -0.01, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    assert_eq!(way.apply_to_point([200.0, 0.0]), None);
    let [left, _, right, _] = way.apply_to([0.0, 0.0, 200.0, 10.0]);
    assert_near(left, 0.0);
    assert!(right > 1000.0);
}
