use rikka_nt_motion::Outline;
use rikka_vector::{FillRule, Verb};

use crate::{assert_near, words};

const BEGIN: u8 = 0;
const END: u8 = 1;
const LINE: u8 = 2;
const ARC: u8 = 3;

fn piece(kind: u8, flags: [u8; 2], numbers: &[f32]) -> Vec<u8> {
    let head = [kind, 0, flags[0], flags[1], 0, 0, 0, 0];
    let numbers: Vec<u32> = numbers.iter().map(|number| number.to_bits()).collect();
    [&head[..], &words(&numbers)].concat()
}

fn square() -> Vec<u8> {
    [
        piece(BEGIN, [1, 0], &[0.0, 0.0]),
        piece(LINE, [0; 2], &[10.0, 0.0]),
        piece(LINE, [0; 2], &[10.0, 10.0]),
        piece(LINE, [0; 2], &[0.0, 10.0]),
        piece(END, [1, 0], &[]),
    ]
    .concat()
}

#[test]
fn reads_what_programs_draw() {
    let outline = Outline::read(&square());
    assert_eq!(outline.rule, FillRule::NonZero);
    let verbs = [Verb::Move, Verb::Line, Verb::Line, Verb::Line, Verb::Close];
    assert_eq!(outline.path.verbs(), verbs);
    let bounds = outline.path.bounds().unwrap();
    assert_eq!((bounds.size.width, bounds.size.height), (10.0, 10.0));
}

#[test]
fn arcs_take_the_side_asked_for() {
    for (is_clockwise, top, bottom) in [(1, -5.0, 0.0), (0, 0.0, 5.0)] {
        let bytes = [
            piece(BEGIN, [0; 2], &[0.0, 0.0]),
            piece(ARC, [is_clockwise, 0], &[10.0, 0.0, 5.0, 5.0, 0.0]),
        ]
        .concat();
        let outline = Outline::read(&bytes);
        let bounds = outline.path.bounds().unwrap();
        assert_near(bounds.origin.y, top);
        assert_near(bounds.origin.y + bounds.size.height, bottom);
        let end = outline.path.current().unwrap();
        assert_near(end.x, 10.0);
        assert_near(end.y, 0.0);
    }
}

#[test]
fn trims_by_length_and_over_the_end() {
    let len = |outline: &Outline| -> f32 {
        let points = outline.path.points();
        let mut last = None;
        let mut len = 0.0;
        for (verb, point) in outline.path.verbs().iter().zip(points) {
            let point = *point;
            if let (Verb::Line, Some(last)) = (verb, last) {
                len += point.distance(last);
            }
            last = Some(point);
        }
        len
    };
    let mut first_side = Outline::read(&square());
    first_side.trim(0.0, 0.25);
    let bounds = first_side.path.bounds().unwrap();
    assert_near(bounds.size.width, 10.0);
    assert_near(bounds.size.height, 0.0);
    for (start, end, expected) in [(0.1, 0.6, 20.0), (0.9, 1.15, 10.0), (0.0, 1.0, 40.0)] {
        let mut outline = Outline::read(&square());
        outline.trim(start, end);
        assert_near(len(&outline), expected);
    }
}

#[test]
fn stops_at_a_piece_that_is_cut_off() {
    let bytes = square();
    let outline = Outline::read(&bytes[..bytes.len() - 12]);
    assert_eq!(outline.path.verbs().len(), 3);
}
