//! What fingers and pens do on a touch screen, and what tells of it.

/// `POINTER_FLAG`s, of which messages carry the lower half.
pub mod flag {
    pub const NEW: u32 = 1 << 0;
    pub const IN_RANGE: u32 = 1 << 1;
    pub const IN_CONTACT: u32 = 1 << 2;
    pub const FIRST_BUTTON: u32 = 1 << 4;
    pub const SECOND_BUTTON: u32 = 1 << 5;
    pub const PRIMARY: u32 = 1 << 13;
    pub const CONFIDENCE: u32 = 1 << 14;
    pub const CANCELED: u32 = 1 << 15;
    pub const DOWN: u32 = 1 << 16;
    pub const UPDATE: u32 = 1 << 17;
    pub const UP: u32 = 1 << 18;
}

/// Where a finger or pen is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Away,
    /// Close enough to be seen.
    Hovering,
    Touching,
}

/// What a window is told of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Enter,
    Down,
    Update,
    Up,
    Leave,
}

impl Phase {
    /// Goes on as the flags of a pointer say; nothing where these make no sense
    /// or do not fit to where it was.
    #[must_use]
    pub fn follow(self, flags: u32) -> Option<(Self, &'static [Step])> {
        const WAYS: u32 = flag::DOWN | flag::UPDATE | flag::UP | flag::IN_RANGE | flag::IN_CONTACT;
        const PRESSED: u32 = flag::DOWN | flag::IN_RANGE | flag::IN_CONTACT;
        const DRAGGED: u32 = flag::UPDATE | flag::IN_RANGE | flag::IN_CONTACT;
        const HOVERED: u32 = flag::UPDATE | flag::IN_RANGE;
        const LIFTED: u32 = flag::UP | flag::IN_RANGE;
        Some(match (self, flags & WAYS) {
            (Self::Away, PRESSED) => (Self::Touching, &[Step::Enter, Step::Down]),
            (Self::Hovering, PRESSED) => (Self::Touching, &[Step::Down]),
            (Self::Touching, DRAGGED) => (Self::Touching, &[Step::Update]),
            (Self::Away, HOVERED) => (Self::Hovering, &[Step::Enter, Step::Update]),
            (Self::Hovering, HOVERED) => (Self::Hovering, &[Step::Update]),
            (Self::Hovering, flag::UPDATE) => (Self::Away, &[Step::Update, Step::Leave]),
            (Self::Touching, LIFTED) => (Self::Hovering, &[Step::Up]),
            (Self::Touching, flag::UP) => (Self::Away, &[Step::Up, Step::Leave]),
            _ => return None,
        })
    }
}

/// Pixels in hundredths of a millimetre.
#[must_use]
pub fn himetric(pixels: i32, dots_per_inch: u32) -> i32 {
    const PER_INCH: i64 = 2540;
    let dots = i64::from(dots_per_inch.max(1));
    (i64::from(pixels) * PER_INCH / dots) as i32
}

/// The `TOUCHEVENTF` marks `WM_TOUCH` tells of a finger with these flags.
#[must_use]
pub fn touch_marks(flags: u32, is_pen: bool) -> u32 {
    const NO_CONFIDENCE: u32 = 0x80;
    let marks = [
        (flags & flag::UPDATE != 0, 0x01),
        (flags & flag::DOWN != 0, 0x02),
        (flags & flag::UP != 0, 0x04),
        (flags & flag::IN_RANGE != 0, 0x08),
        (flags & flag::PRIMARY != 0, 0x10),
        (is_pen, 0x40),
        (flags & flag::CANCELED != 0, NO_CONFIDENCE),
    ];
    marks
        .into_iter()
        .filter(|(is_set, _)| *is_set)
        .fold(0, |all, (_, mark)| all | mark)
}

/// `POINTER_BUTTON_CHANGE_TYPE` of a first or second button going down or up.
#[must_use]
pub fn button_change(flags: u32) -> u32 {
    let first = if flags & flag::SECOND_BUTTON != 0 {
        3
    } else {
        1
    };
    if flags & flag::DOWN != 0 {
        first
    } else if flags & flag::UP != 0 {
        first + 1
    } else {
        0
    }
}

/// What the mouse does, told as that of a pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseStep {
    pub step: Step,
    pub flags: u32,
    /// `POINTER_BUTTON_CHANGE_TYPE`.
    pub change: u32,
}

/// Turns a message of a button or move of the mouse, with the `MK` marks of the
/// keys held after it, into a step of a pointer: only the first button that
/// goes down touches, and only the last that goes up lifts. `is_fifth` tells
/// the two buttons at the side apart.
#[must_use]
pub fn mouse_step(message: u32, keys: u32, is_fifth: bool) -> Option<MouseStep> {
    const HELD: [(u32, u32); 5] = [
        (0x01, 1 << 4),
        (0x02, 1 << 5),
        (0x10, 1 << 6),
        (0x20, 1 << 7),
        (0x40, 1 << 8),
    ];
    const FIRST_PRESS: u32 = 0x0201;
    const MOVE: u32 = 0x0200;
    const PER_BUTTON: u32 = 3;
    const RELEASE: u32 = 1;
    let held = HELD.iter().filter(|(key, _)| keys & key != 0);
    let buttons = held.clone().fold(0, |all, (_, button)| all | button);
    let mut flags = flag::IN_RANGE | flag::PRIMARY | flag::CONFIDENCE | buttons;
    if buttons != 0 {
        flags |= flag::IN_CONTACT;
    }
    let (number, is_release) = match message {
        MOVE => {
            return Some(MouseStep {
                step: Step::Update,
                flags: flags | flag::UPDATE,
                change: 0,
            });
        }
        0x0201..=0x0209 => (
            (message - FIRST_PRESS) / PER_BUTTON,
            (message - FIRST_PRESS) % PER_BUTTON == RELEASE,
        ),
        0x020b..=0x020d => (3 + u32::from(is_fifth), message == 0x020c),
        _ => return None,
    };
    let (step, way) = match (is_release, held.count()) {
        (false, 1) => (Step::Down, flag::DOWN),
        (true, 0) => (Step::Up, flag::UP),
        _ => (Step::Update, flag::UPDATE),
    };
    Some(MouseStep {
        step,
        flags: flags | way,
        change: number * 2 + 1 + u32::from(is_release),
    })
}
