use rikka_nt_measures::contact::{
    Phase, Step, button_change, flag, himetric, mouse_step, touch_marks,
};

const PRESS: u32 = flag::DOWN | flag::IN_RANGE | flag::IN_CONTACT;
const DRAG: u32 = flag::UPDATE | flag::IN_RANGE | flag::IN_CONTACT;
const HOVER: u32 = flag::UPDATE | flag::IN_RANGE;

#[test]
fn a_finger_is_told_of_from_its_coming_to_its_going() {
    let ways: [(u32, Phase, &[Step]); 3] = [
        (PRESS, Phase::Touching, &[Step::Enter, Step::Down]),
        (DRAG, Phase::Touching, &[Step::Update]),
        (flag::UP, Phase::Away, &[Step::Up, Step::Leave]),
    ];
    let mut phase = Phase::Away;
    for (flags, next, steps) in ways {
        assert_eq!(phase.follow(flags | flag::PRIMARY), Some((next, steps)));
        phase = next;
    }
}

#[test]
fn a_pen_hovers_before_and_after_it_touches() {
    let ways = [
        (HOVER, Phase::Hovering),
        (PRESS, Phase::Touching),
        (flag::UP | flag::IN_RANGE, Phase::Hovering),
        (flag::UPDATE, Phase::Away),
    ];
    let mut phase = Phase::Away;
    for (flags, next) in ways {
        phase = phase.follow(flags).unwrap().0;
        assert_eq!(phase, next);
    }
}

#[test]
fn what_cannot_follow_is_refused() {
    let cases = [
        (Phase::Away, DRAG),
        (Phase::Away, flag::UP),
        (Phase::Touching, PRESS),
        (Phase::Touching, HOVER),
        (Phase::Away, flag::DOWN),
        (Phase::Away, PRESS | flag::UP),
    ];
    for (phase, flags) in cases {
        assert_eq!(phase.follow(flags), None, "{phase:?} {flags:#x}");
    }
}

#[test]
fn numbers_are_those_programs_know() {
    assert_eq!(himetric(96, 96), 2540);
    assert_eq!(himetric(-192, 192), -2540);
    assert_eq!(touch_marks(PRESS | flag::PRIMARY, false), 0x1a);
    assert_eq!(touch_marks(flag::UP, true), 0x44);
    assert_eq!(button_change(PRESS | flag::FIRST_BUTTON), 1);
    assert_eq!(button_change(flag::UP | flag::SECOND_BUTTON), 4);
    assert_eq!(button_change(DRAG), 0);
}

#[test]
fn a_mouse_touches_from_its_first_button_to_its_last() {
    const IN_CONTACT: u32 = flag::IN_CONTACT;
    let cases = [
        (0x0200, 0x00, Step::Update, 0, 0),
        (0x0201, 0x01, Step::Down, 1, IN_CONTACT),
        (0x0204, 0x03, Step::Update, 3, IN_CONTACT),
        (0x0202, 0x02, Step::Update, 2, IN_CONTACT),
        (0x0205, 0x00, Step::Up, 4, 0),
        (0x0209, 0x10, Step::Down, 5, IN_CONTACT),
        (0x020b, 0x40, Step::Down, 9, IN_CONTACT),
    ];
    for (message, keys, step, change, contact) in cases {
        let told = mouse_step(message, keys, message == 0x020b).unwrap();
        assert_eq!((told.step, told.change), (step, change), "{message:#x}");
        assert_eq!(told.flags & IN_CONTACT, contact, "{message:#x}");
    }
    assert_eq!(mouse_step(0x020a, 0, false), None);
}
