use rikka_nt_motion::{Formula, Kind, Quantity};

use crate::{assert_near, words};

const NUMBER: u32 = 1;
const VECTOR: u32 = 2;
const REFER: u32 = 9;
const ADD: u32 = 13;
const MULTIPLY: u32 = 15;
const REMAINDER: u32 = 17;
const CLAMP: u32 = 20;
const MIX: u32 = 24;
const LENGTH: u32 = 28;
const SINE: u32 = 35;
const TO_RADIANS: u32 = 50;
const DECIDE: u32 = 51;
const IS_MORE: u32 = 57;
const VECTOR_OF: u32 = 62;
const PICK: u32 = 101;

fn number(value: f32) -> [u32; 2] {
    [NUMBER, value.to_bits()]
}

fn solve(steps: &[u32], known: &[Quantity]) -> Option<Quantity> {
    Formula::read(&words(steps))?.value(|place| known.get(place).copied())
}

#[test]
fn applies_functions_to_what_was_put_before_them() {
    let [two, three, ten] = [2.0, 3.0, 10.0].map(number);
    let cases = [
        ([&two[..], &three, &[ADD]].concat(), 5.0),
        ([&two[..], &three, &ten, &[ADD, MULTIPLY]].concat(), 26.0),
        ([&ten[..], &three, &[REMAINDER]].concat(), 1.0),
        ([&ten[..], &two, &three, &[CLAMP]].concat(), 3.0),
        ([&two[..], &ten, &number(0.25), &[MIX]].concat(), 4.0),
        ([&number(30.0)[..], &[TO_RADIANS, SINE]].concat(), 0.5),
        (
            [&number(3.0)[..], &number(4.0), &[VECTOR_OF, LENGTH]].concat(),
            5.0,
        ),
    ];
    for (steps, expected) in cases {
        let value = solve(&steps, &[]).unwrap();
        assert_eq!(value.kind(), Kind::Scalar);
        assert_near(value.parts()[0], expected);
    }
}

#[test]
fn takes_only_the_way_a_decision_tells() {
    let missing = [REFER, 7];
    let steps = |value: f32| {
        [
            &[REFER, 0][..],
            &number(value),
            &[IS_MORE, DECIDE, 8, 8],
            &number(1.0),
            &missing,
        ]
        .concat()
    };
    let known = [Quantity::scalar(5.0)];
    assert_eq!(solve(&steps(4.0), &known), Some(Quantity::scalar(1.0)));
    assert_eq!(solve(&steps(6.0), &known), None);
}

#[test]
fn picks_parts_in_the_order_asked_for() {
    const IN_TWO_BITS: u32 = 1;
    let backwards = [PICK, IN_TWO_BITS, 2, 0b01_00];
    let steps = [
        &[VECTOR, 3.0f32.to_bits(), 4.0f32.to_bits()][..],
        &backwards,
    ]
    .concat();
    let value = solve(&steps, &[]).unwrap();
    assert_eq!(value.parts(), [4.0, 3.0]);
}

#[test]
fn refuses_steps_it_does_not_know_or_that_are_cut_off() {
    for steps in [&[250][..], &[NUMBER], &[DECIDE, 8, 8]] {
        assert_eq!(Formula::read(&words(steps)), None, "{steps:?}");
    }
    assert_eq!(solve(&[ADD], &[]), None);
}
