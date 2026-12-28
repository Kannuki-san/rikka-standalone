use rikka_nt_motion::{Force, Glide, Pace};

use crate::assert_near;

const SECOND: i64 = 10_000_000;
const PACE: Pace = Pace {
    least: 30.0,
    most: 10_000.0,
};
const ENDLESS: [f32; 2] = [f32::MIN, f32::MAX];

#[test]
fn slows_down_until_it_stands_still() {
    let mut glide = Glide::new(0.0, 1000.0, 0.05, PACE, 0).unwrap();
    let decay = 0.05f32.ln();
    let (after_a_half, is_still) = glide.at(SECOND / 2, ENDLESS);
    assert_near(after_a_half, 1000.0 * (0.05f32.sqrt() - 1.0) / decay);
    assert!(!is_still);
    let (end, is_still) = glide.at(10 * SECOND, ENDLESS);
    assert!((end - (30.0 - 1000.0) / decay).abs() < 0.1);
    assert!(is_still);
    assert_near(end, glide.end());
}

#[test]
fn does_not_move_when_it_is_too_slow() {
    assert!(Glide::new(0.0, 20.0, 0.05, PACE, 0).is_none());
}

#[test]
fn ends_where_it_is_told_to() {
    let mut glide = Glide::new(100.0, -1000.0, 0.05, PACE, 0).unwrap();
    glide.end_at(-500.0);
    let (end, is_still) = glide.at(10 * SECOND, ENDLESS);
    assert!((end + 500.0).abs() < 0.1, "{end}");
    assert!(is_still);
}

#[test]
fn comes_back_to_the_end_it_went_over() {
    let mut glide = Glide::new(0.0, 2000.0, 0.05, PACE, 0).unwrap();
    let room = [0.0, 100.0];
    let farthest = (0..120)
        .map(|frame| glide.at(frame * SECOND / 60, room).0)
        .fold(0.0, f32::max);
    assert!(farthest > 101.0, "{farthest}");
    let (rest, is_still) = glide.at(10 * SECOND, room);
    assert!((rest - 100.0).abs() < 0.1, "{rest}");
    assert!(is_still);
}

#[test]
fn springs_swing_by_their_damping_and_things_that_fall_bounce() {
    let spring = |damping| Force::Spring {
        damping,
        period: 1.0,
    };
    assert_near(spring(0.0).distance(10.0, 0.0, 0.5).0, -10.0);
    assert_near(spring(0.0).distance(10.0, 0.0, 1.0).0, 10.0);
    let tau = std::f32::consts::TAU;
    assert_near(
        spring(1.0).distance(10.0, 0.0, 0.25).0,
        10.0 * (1.0 + tau / 4.0) * (-tau / 4.0).exp(),
    );
    let slow = spring(2.0);
    assert!((1..40).all(|step| slow.distance(10.0, 0.0, step as f32 / 10.0).0 >= 0.0));
    assert!(slow.distance(10.0, 0.0, 20.0).1);

    let fall = Force::Gravity {
        acceleration: 2.0,
        restitution: 0.5,
    };
    assert_near(fall.distance(4.0, 0.0, 1.0).0, 3.0);
    assert_near(fall.distance(4.0, 0.0, 3.0).0, 1.0);
    assert_eq!(fall.distance(4.0, 0.0, 60.0), (0.0, true));
}
