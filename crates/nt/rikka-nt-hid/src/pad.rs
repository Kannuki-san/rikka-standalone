/// `XINPUT_GAMEPAD_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum Button {
    Up = 0x0001,
    Down = 0x0002,
    Left = 0x0004,
    Right = 0x0008,
    Start = 0x0010,
    Back = 0x0020,
    LeftStick = 0x0040,
    RightStick = 0x0080,
    LeftShoulder = 0x0100,
    RightShoulder = 0x0200,
    Guide = 0x0400,
    A = 0x1000,
    B = 0x2000,
    X = 0x4000,
    Y = 0x8000,
}

/// The state of a gamepad, with sticks that point right and up when positive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pad {
    pub buttons: u16,
    pub triggers: [u8; 2],
    pub left: [i16; 2],
    pub right: [i16; 2],
}

/// How long the input report is, with its number.
pub const REPORT_LEN: usize = 15;

/// What `xusb22.sys` tells of its gamepads: two sticks, an axis both triggers
/// share, ten buttons and a hat.
pub const REPORT_DESCRIPTOR: [u8; 115] = [
    0x05, 0x01, 0x09, 0x05, 0xa1, 0x01, 0xa1, 0x00, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x27, 0xff,
    0xff, 0x00, 0x00, 0x95, 0x02, 0x75, 0x10, 0x81, 0x02, 0xc0, 0xa1, 0x00, 0x09, 0x33, 0x09, 0x34,
    0x15, 0x00, 0x27, 0xff, 0xff, 0x00, 0x00, 0x95, 0x02, 0x75, 0x10, 0x81, 0x02, 0xc0, 0xa1, 0x00,
    0x09, 0x32, 0x15, 0x00, 0x27, 0xff, 0xff, 0x00, 0x00, 0x95, 0x01, 0x75, 0x10, 0x81, 0x02, 0xc0,
    0x05, 0x09, 0x19, 0x01, 0x29, 0x0a, 0x15, 0x00, 0x25, 0x01, 0x95, 0x0a, 0x75, 0x01, 0x81, 0x02,
    0x05, 0x01, 0x09, 0x39, 0x15, 0x01, 0x25, 0x08, 0x35, 0x00, 0x46, 0x3b, 0x01, 0x66, 0x14, 0x00,
    0x75, 0x04, 0x95, 0x01, 0x81, 0x42, 0x75, 0x02, 0x95, 0x01, 0x81, 0x03, 0x75, 0x08, 0x95, 0x02,
    0x81, 0x03, 0xc0,
];

impl Pad {
    #[must_use]
    pub fn is_pressed(&self, button: Button) -> bool {
        self.buttons & button as u16 != 0
    }

    pub fn set(&mut self, button: Button, is_pressed: bool) {
        if is_pressed {
            self.buttons |= button as u16;
        } else {
            self.buttons &= !(button as u16);
        }
    }

    fn hat(&self) -> u8 {
        let axis = |less: Button, more: Button| {
            i8::from(self.is_pressed(more)) - i8::from(self.is_pressed(less))
        };
        match (
            axis(Button::Left, Button::Right),
            axis(Button::Down, Button::Up),
        ) {
            (0, 1) => 1,
            (1, 1) => 2,
            (1, 0) => 3,
            (1, -1) => 4,
            (0, -1) => 5,
            (-1, -1) => 6,
            (-1, 0) => 7,
            (-1, 1) => 8,
            _ => 0,
        }
    }

    /// The input report that goes with `REPORT_DESCRIPTOR`.
    #[must_use]
    pub fn report(&self) -> [u8; REPORT_LEN] {
        const MIDDLE: i32 = 0x8000;
        const STEPS: i32 = 128;
        const ORDER: [Button; 10] = [
            Button::A,
            Button::B,
            Button::X,
            Button::Y,
            Button::LeftShoulder,
            Button::RightShoulder,
            Button::Back,
            Button::Start,
            Button::LeftStick,
            Button::RightStick,
        ];
        let across = |value: i16| (i32::from(value) + MIDDLE) as u16;
        let down = |value: i16| (MIDDLE - 1 - i32::from(value)) as u16;
        let [left, right] = self.triggers.map(i32::from);
        let buttons = ORDER
            .iter()
            .enumerate()
            .filter(|(_, button)| self.is_pressed(**button))
            .fold(0u16, |bits, (index, _)| bits | 1 << index);
        let halves = [
            across(self.left[0]),
            down(self.left[1]),
            across(self.right[0]),
            down(self.right[1]),
            (MIDDLE + (left - right) * STEPS) as u16,
            buttons | u16::from(self.hat()) << ORDER.len(),
        ];
        let mut report = [0; REPORT_LEN];
        for (to, half) in report[1..].as_chunks_mut::<2>().0.iter_mut().zip(halves) {
            to.copy_from_slice(&half.to_le_bytes());
        }
        report
    }
}
