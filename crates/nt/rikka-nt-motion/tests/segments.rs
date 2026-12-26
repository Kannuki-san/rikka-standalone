use rikka_nt_motion::segments::{Segment, value_at};

use crate::{assert_near, words};

const SECOND: i64 = 10_000_000;
const CUBIC: u32 = 1;
const SINE: u32 = 2;
const REPEAT: u32 = 3;
const END: u32 = 4;
const REVERSE: u32 = 5;
const HOLD: u32 = 6;

fn segment(kind: u32, start: i64, rest: [u32; 4]) -> Vec<u8> {
    let [first, second, third, fourth] = rest;
    words(&[
        kind,
        0,
        start as u32,
        (start >> 32) as u32,
        first,
        second,
        third,
        fourth,
    ])
}

fn cubic(start: i64, powers: [f32; 4]) -> Vec<u8> {
    segment(CUBIC, start, powers.map(f32::to_bits))
}

fn check(parts: &[Vec<u8>], cases: &[(f64, f32, bool)]) {
    let segments = Segment::read_all(&parts.concat());
    assert_eq!(segments.len(), parts.len());
    for (time, expected, moves) in cases {
        let (value, goes_on) = value_at(&segments, (time * SECOND as f64) as i64);
        assert_near(value, *expected);
        assert_eq!(goes_on, *moves, "at {time}");
    }
}

#[test]
fn follows_curves_until_the_end() {
    let parts = [
        cubic(0, [1.0, 0.0, 2.0, 3.0]),
        segment(END, 2 * SECOND, [9.0f32.to_bits(), 0, 0, 0]),
    ];
    check(
        &parts,
        &[(0.0, 3.0, true), (1.0, 6.0, true), (5.0, 9.0, false)],
    );
}

#[test]
fn repeats_and_goes_back_over_what_was_before() {
    let rise = cubic(0, [0.0, 0.0, 1.0, 0.0]);
    let repeated = [
        rise.clone(),
        segment(REPEAT, 2 * SECOND, [SECOND as u32, 0, 0, 0]),
    ];
    check(
        &repeated,
        &[(1.5, 1.5, true), (2.25, 1.25, true), (3.5, 1.5, true)],
    );
    let reversed = [rise.clone(), segment(REVERSE, 2 * SECOND, [0; 4])];
    check(&reversed, &[(2.5, 1.5, true), (4.0, 0.0, false)]);
    let held = [rise, segment(HOLD, 2 * SECOND, [0; 4])];
    check(&held, &[(7.0, 2.0, false)]);
}

#[test]
fn swings_for_ever() {
    let speed = std::f32::consts::TAU;
    let swing = [1.0, 2.0, speed, 0.0].map(f32::to_bits);
    check(
        &[segment(SINE, 0, swing)],
        &[(0.25, 3.0, true), (0.75, -1.0, true)],
    );
}
