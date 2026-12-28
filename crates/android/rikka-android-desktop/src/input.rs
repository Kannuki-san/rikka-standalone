/// What the person does in a window. Places are in pixels of the window, times
/// in milliseconds of an unknown start.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    PointerMoved {
        time: u32,
        x: f64,
        y: f64,
    },
    /// The pointer is held and was pushed so far.
    PointerPushed {
        x: f64,
        y: f64,
    },
    PointerLeft {
        time: u32,
    },
    /// A button of the pointer, by its number of Linux.
    Button {
        time: u32,
        button: u32,
        is_pressed: bool,
    },
    Scrolled {
        time: u32,
        scroll: Scroll,
    },
    /// A key, by its number of Linux.
    Key {
        time: u32,
        key: u32,
        is_pressed: bool,
    },
    /// The modifier keys that are held, and those that are locked, in the bits
    /// of X11, and which layout the keys type in.
    Modifiers {
        held: u32,
        locked: u32,
        layout: u32,
    },
    TouchDown {
        time: u32,
        finger: i32,
        x: f64,
        y: f64,
    },
    TouchMoved {
        time: u32,
        finger: i32,
        x: f64,
        y: f64,
    },
    TouchUp {
        time: u32,
        finger: i32,
    },
    /// All touches that belong together have been told.
    TouchFrame,
    TouchCanceled,
}

/// How far a wheel or a touchpad scrolls, in notches of a wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scroll {
    pub horizontal: f64,
    pub vertical: f64,
}
