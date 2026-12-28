use std::collections::HashMap;

use rikka_nt_kernel::subsystem::User;
use rikka_nt_shared::Mutex;

use super::session;
use crate::geometry::Rect;
use crate::messages::bytes_of;
use crate::metrics::Dots;
use crate::session::Session;

#[derive(Debug, Default)]
pub(crate) struct Parameters(Mutex<HashMap<u32, u32>>);

const MOUSE: u32 = 0x0003;
const ICON_WIDTH: u32 = 0x000d;
const ICON_HEIGHT: u32 = 0x0018;
const ICON_FONT: u32 = 0x001f;
const FRAME_METRICS: u32 = 0x0029;
const MINIMIZED_METRICS: u32 = 0x002b;
const ICON_METRICS: u32 = 0x002d;
const WORK_AREA: u32 = 0x0030;
const FILTER_KEYS: u32 = 0x0032;
const TOGGLE_KEYS: u32 = 0x0034;
const MOUSE_KEYS: u32 = 0x0036;
const STICKY_KEYS: u32 = 0x003a;
const ACCESS_TIMEOUT: u32 = 0x003c;
const SERIAL_KEYS: u32 = 0x003e;
const SOUND_SENTRY: u32 = 0x0040;
const HIGH_CONTRAST: u32 = 0x0042;
const ANIMATION: u32 = 0x0048;
const FONT_SMOOTHING: u32 = 0x004a;
const WALLPAPER: u32 = 0x0073;
const AUDIO_DESCRIPTION: u32 = 0x0074;
const TOUCH_PREDICTION: u32 = 0x009c;
const FIRST_DIRECT: u32 = 0x1000;

const ICON_SPACING: u32 = 75;

const WORDS: [(u32, u32); 83] = [
    (0x0001, 1),
    (0x0005, 1),
    (0x000a, 31),
    (0x000e, 0),
    (0x0010, 0),
    (0x0012, 0),
    (0x0016, 1),
    (0x0019, 1),
    (0x001b, 0),
    (0x0023, 1),
    (0x0026, 1),
    (0x0038, 0),
    (0x0044, 0),
    (0x0046, 0),
    (FONT_SMOOTHING, 1),
    (0x004f, 0),
    (0x0050, 0),
    (0x0053, 0),
    (0x0054, 0),
    (0x005e, 0),
    (0x005f, 0),
    (0x0062, 4),
    (0x0064, 4),
    (0x0066, 400),
    (0x0068, 3),
    (0x006a, 400),
    (0x006c, 3),
    (0x006e, 1),
    (0x0070, 10),
    (0x0072, 0),
    (0x0076, 0),
    (0x0078, 5000),
    (0x007a, 5000),
    (0x007c, 5000),
    (0x007e, 0),
    (0x0080, 0),
    (0x0082, 1),
    (0x0084, 0),
    (0x0086, 0),
    (0x0088, 0),
    (0x008a, 0),
    (0x008c, 1),
    (0x008e, 1),
    (0x0090, 1),
    (0x009e, 0),
    (0x1000, 0),
    (0x1002, 0),
    (0x1004, 0),
    (0x1006, 0),
    (0x1008, 1),
    (0x100a, 0),
    (0x100c, 0),
    (0x100e, 1),
    (0x1012, 0),
    (0x1014, 0),
    (0x1016, 0),
    (0x1018, 0),
    (0x101a, 0),
    (0x101c, 0),
    (0x101e, 0),
    (0x1020, 0),
    (0x1022, 1),
    (0x1024, 1),
    (0x1026, 1),
    (0x103e, 1),
    (0x1040, 0),
    (0x1042, 1),
    (0x1048, 1),
    (0x2000, 200_000),
    (0x2002, 0),
    (0x2004, 7),
    (0x2006, 1),
    (0x2008, 1200),
    (0x200a, 2),
    (0x200c, 1400),
    (0x200e, 1),
    (0x2010, 1),
    (0x2012, 1),
    (0x2016, 5),
    (0x201c, 2),
    (0x2020, 0),
    (0x2022, 5000),
    (0x2024, 1),
];

fn usual(action: u32) -> Option<u32> {
    let found = WORDS.iter().find(|(known, _)| *known == action);
    found.map(|(_, value)| *value)
}

impl Parameters {
    pub(crate) fn get(&self, action: u32) -> Option<u32> {
        let changed = self.0.lock().get(&action).copied();
        changed.or_else(|| usual(action))
    }

    fn set(&self, action: u32, value: u32) {
        self.0.lock().insert(action, value);
    }
}

fn halves(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn title_font(dots: Dots) -> Vec<u8> {
    bytes_of(&dots.title_font())
}

fn frame_metrics(dots: Dots) -> Vec<u8> {
    let sizes = |sizes: &[i32]| {
        let scaled: Vec<u32> = sizes.iter().map(|size| dots.scale(*size) as u32).collect();
        halves(&scaled)
    };
    [
        halves(&[1]),
        sizes(&[17, 17, 36, 22]),
        title_font(dots),
        sizes(&[22, 22]),
        title_font(dots),
        sizes(&[19, 19]),
        title_font(dots),
        title_font(dots),
        title_font(dots),
        sizes(&[4]),
    ]
    .concat()
}

fn structure(action: u32, dots: Dots) -> Option<Vec<u8>> {
    const CAN_BE_TURNED_ON: u32 = 0x7e;
    const HIDES_MINIMIZED: u32 = 8;
    Some(match action {
        FRAME_METRICS => frame_metrics(dots),
        MINIMIZED_METRICS => halves(&[154, 0, 0, HIDES_MINIMIZED]),
        ICON_METRICS => [halves(&[ICON_SPACING, ICON_SPACING, 1]), title_font(dots)].concat(),
        FILTER_KEYS => halves(&[CAN_BE_TURNED_ON, 1000, 1000, 500, 0]),
        TOGGLE_KEYS => halves(&[0x3e]),
        MOUSE_KEYS => halves(&[0x3e, 80, 40, 0, 0, 0]),
        STICKY_KEYS => halves(&[0x1fe & !1]),
        ACCESS_TIMEOUT => halves(&[2, 300_000]),
        SERIAL_KEYS => halves(&[0]),
        SOUND_SENTRY => halves(&[2]),
        HIGH_CONTRAST => halves(&[CAN_BE_TURNED_ON]),
        ANIMATION => halves(&[0]),
        AUDIO_DESCRIPTION => halves(&[0, 0]),
        TOUCH_PREDICTION => halves(&[8, 8, 1]),
        _ => return None,
    })
}

pub(super) fn ask_or_tell(action: u32, value: u32, to: User<u8>, _flags: u32) -> bool {
    let Some(session) = session() else {
        return false;
    };
    ask_or_tell_in(session, session.dots(), action, value, to)
}

const RELOADS_POINTERS: u32 = 0x57;

fn ask_or_tell_in(session: &Session, dots: Dots, action: u32, value: u32, to: User<u8>) -> bool {
    let word = |value: u32| to.cast::<u32>().write(value).is_ok();
    match action {
        RELOADS_POINTERS => super::input::reload_standard(),
        MOUSE => to.write_all(&halves(&[6, 10, 1])).is_ok(),
        ICON_FONT => to.write_all(&title_font(dots)).is_ok(),
        WORK_AREA => to.cast::<Rect>().write(session.screen()).is_ok(),
        WALLPAPER => value > 0 && to.cast::<u16>().write(0).is_ok(),
        ICON_WIDTH | ICON_HEIGHT => to.is_null() || word(ICON_SPACING),
        _ => {
            if let Some(contents) = structure(action, dots) {
                let Ok(len) = to.cast::<u32>().read() else {
                    return false;
                };
                let room = (len as usize).saturating_sub(size_of::<u32>());
                let contents = &contents[..contents.len().min(room)];
                return to.byte_offset(size_of::<u32>()).write_all(contents).is_ok();
            }
            if let Some(known) = session.parameters.get(action) {
                return word(known);
            }
            if let Some(asked) = action
                .checked_sub(1)
                .filter(|&action| usual(action).is_some())
            {
                let value = if action < FIRST_DIRECT {
                    value
                } else {
                    to.address() as u32
                };
                session.parameters.set(asked, value);
                return true;
            }
            tracing::debug!(action, "unknown system parameter");
            action % 2 == 1
        }
    }
}

pub(super) fn ask_or_tell_for_resolution(
    action: u32,
    value: u32,
    to: User<u8>,
    _flags: u32,
    dots: u32,
) -> bool {
    session().is_some_and(|session| ask_or_tell_in(session, Dots(dots as u16), action, value, to))
}
