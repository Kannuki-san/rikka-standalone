use rikka_nt_video::{Placement, Turn};

fn at(placement: &Placement, x: f32, y: f32) -> [f32; 2] {
    placement.way().map(|[a, b, c]| a * x + b * y + c)
}

fn whole(turn: Turn, mirrors: [bool; 2]) -> Placement {
    let size = [4.0, 2.0];
    let [width, height] = Placement::turned(size, turn);
    Placement {
        size,
        source: [0.0, 0.0, width, height],
        target: [10.0, 20.0, 10.0 + width, 20.0 + height],
        turn,
        mirrors,
    }
}

#[test]
fn corners_go_where_turns_and_mirrors_put_them() {
    let cases = [
        (Turn::None, [false; 2], [0.0, 0.0]),
        (Turn::Quarter, [false; 2], [0.0, 2.0]),
        (Turn::Half, [false; 2], [4.0, 2.0]),
        (Turn::ThreeQuarters, [false; 2], [4.0, 0.0]),
        (Turn::None, [true, false], [4.0, 0.0]),
        (Turn::None, [false, true], [0.0, 2.0]),
        (Turn::Quarter, [true, false], [0.0, 0.0]),
    ];
    for (turn, mirrors, upper_left) in cases {
        let placement = whole(turn, mirrors);
        assert_eq!(
            at(&placement, 10.0, 20.0),
            upper_left,
            "{turn:?} {mirrors:?}"
        );
        assert_eq!(
            placement.seen(),
            [0.0, 0.0, 4.0, 2.0],
            "{turn:?} {mirrors:?}"
        );
    }
}

#[test]
fn a_part_is_cut_out_and_enlarged() {
    let placement = Placement {
        size: [100.0, 100.0],
        source: [20.0, 40.0, 40.0, 60.0],
        target: [0.0, 0.0, 200.0, 100.0],
        turn: Turn::None,
        mirrors: [false; 2],
    };
    assert_eq!(at(&placement, 100.0, 50.0), [30.0, 50.0]);
    assert_eq!(placement.seen(), [20.0, 40.0, 40.0, 60.0]);
}

#[test]
fn an_area_of_the_picture_is_what_is_seen_however_it_is_oriented() {
    const AREA: [f32; 4] = [1.0, 0.0, 3.0, 1.0];
    for number in 0..8 {
        let (turn, mirrors) = Turn::from_orientation(number);
        let placement = Placement {
            source: Placement::area_of([4.0, 2.0], AREA, turn, mirrors),
            ..whole(turn, mirrors)
        };
        assert_eq!(placement.seen(), AREA, "{number}");
    }
}
