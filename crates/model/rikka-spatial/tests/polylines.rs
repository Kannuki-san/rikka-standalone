use glam::Vec3;
use rikka_spatial::Polyline;

fn bent() -> Polyline {
    Polyline::new([Vec3::ZERO, Vec3::X, Vec3::new(1.0, 3.0, 0.0)])
}

#[test]
fn shares_count_the_length_and_not_the_points() {
    let line = bent();
    assert_eq!(line.length(), 4.0);
    assert_eq!(line.shares().collect::<Vec<_>>(), [0.0, 0.25, 1.0]);
    assert_eq!(line.nearest_to_share(0.6), Some(1));
    assert_eq!(line.nearest_to_share(0.7), Some(2));
}

#[test]
fn closest_place_lies_between_the_points() {
    let line = bent();
    let near = line.closest(Vec3::new(2.0, 1.5, 0.0)).unwrap();
    assert_eq!(near.point, Vec3::new(1.0, 1.5, 0.0));
    assert_eq!((near.distance, near.share), (1.0, 0.625));
    assert_eq!((near.segment, near.parameter), (1, 0.5));
    let ends = [Vec3::X, Vec3::new(1.0, 3.0, 0.0)];
    assert_eq!(line.piece(near.segment), Some(ends));
    assert_eq!(line.piece(2), None);
}

#[test]
fn lines_without_a_length_have_no_places_between() {
    let dot = Polyline::new([Vec3::ONE]);
    assert_eq!(dot.share(0), Some(0.0));
    assert_eq!(dot.nearest_to_share(1.0), Some(0));
    assert!(dot.closest(Vec3::ZERO).is_none());
    assert_eq!(Polyline::new([]).nearest_to_share(0.5), None);
}
