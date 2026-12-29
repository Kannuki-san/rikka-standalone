use rikka_gamepad::{Button, Pad};
use rikka_nt_hid::{REPORT_LEN, report};

#[test]
fn report_of_pad_at_rest_is_centred() {
    let report = report(&Pad::default());
    let halves: Vec<u16> = report[1..]
        .as_chunks()
        .0
        .iter()
        .map(|half| u16::from_le_bytes(*half))
        .collect();
    assert_eq!(report.len(), REPORT_LEN);
    assert_eq!(halves, [0x8000, 0x7fff, 0x8000, 0x7fff, 0x8000, 0, 0]);
}

#[test]
fn report_holds_buttons_hat_and_triggers() {
    let mut pad = Pad {
        triggers: [255, 0],
        left: [i16::MAX, i16::MAX],
        ..Pad::default()
    };
    pad.set(Button::A, true);
    pad.set(Button::RightStick, true);
    pad.set(Button::Up, true);
    pad.set(Button::Right, true);
    let report = report(&pad);
    let half = |index: usize| u16::from_le_bytes([report[index * 2 + 1], report[index * 2 + 2]]);
    assert_eq!(half(0), 0xffff);
    assert_eq!(half(1), 0);
    assert_eq!(half(4), 0x8000 + 255 * 128);
    assert_eq!(half(5), 1 | 1 << 9 | 2 << 10);
}
