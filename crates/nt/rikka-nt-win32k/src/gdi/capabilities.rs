use rikka_nt_kernel::subsystem::User;
use rikka_nt_measures::device::everything;

use super::{printing, session};
use crate::session::Session;
use crate::worlds::World;

const TECHNOLOGY: u32 = 2;

pub(crate) fn device_caps(dc: u32, index: u32) -> i32 {
    let Some(session) = session() else {
        return 0;
    };
    printing::device_capability(dc, index).unwrap_or_else(|| capability(session, index))
}

fn capability(session: &Session, index: u32) -> i32 {
    let screen = session.screen();
    let exact = session.display.screen_in(World::Exact);
    let dots = i32::from(session.dots().0);
    let millimetres = |pixels: i32| pixels * 254 / (dots * 10);
    match index {
        0 => 0x4000,
        TECHNOLOGY => 1,
        4 => millimetres(screen.width()),
        6 => millimetres(screen.height()),
        8 => screen.width(),
        10 => screen.height(),
        12 => 32,
        14 => 1,
        16 | 18 | 24 | 104 => -1,
        20 => 0,
        22 => 0,
        26 => 0,
        28 => 511,
        30 => 254,
        32 => 32767,
        34 => 30847,
        36 => 1,
        38 => 0x7e99,
        40 | 42 => 36,
        44 => 51,
        88 | 90 => dots,
        106 => 0,
        108 => 0,
        116 => session.display.screen().hertz() as i32,
        117 => exact.height,
        118 => exact.width,
        119 => 0,
        120 => 255,
        121 => 2,
        _ => 0,
    }
}

pub(crate) fn all_device_caps(dc: u32, to: User<i32>) -> bool {
    const MICROMETRES_PER_INCH: i32 = 25_400;
    let Some(session) = session() else {
        return false;
    };
    let size = printing::paper(dc).unwrap_or_else(|| {
        let screen = session.screen();
        let dots = i32::from(session.dots().0);
        [screen.width(), screen.height()].map(|pixels| pixels * MICROMETRES_PER_INCH / dots)
    });
    to.write_all(&everything(size, |index| device_caps(dc, index)))
        .is_ok()
}
