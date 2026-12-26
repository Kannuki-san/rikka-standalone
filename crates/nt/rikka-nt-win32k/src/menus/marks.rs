use super::model::Item;
use crate::cursors::Look;
use crate::gdi::Canvas;
use crate::geometry::Rect;
use crate::session::Session;

const CLOSE: [&str; 9] = [
    "##.....##",
    ".##...##.",
    "..##.##..",
    "...###...",
    "....#....",
    "...###...",
    "..##.##..",
    ".##...##.",
    "##.....##",
];
const MINIMIZE: [&str; 9] = [
    ".........",
    ".........",
    ".........",
    ".........",
    ".........",
    ".........",
    ".........",
    "#########",
    ".........",
];
const MAXIMIZE: [&str; 9] = [
    "#########",
    "#########",
    "#.......#",
    "#.......#",
    "#.......#",
    "#.......#",
    "#.......#",
    "#.......#",
    "#########",
];
const RESTORE: [&str; 9] = [
    "..#######",
    "..#######",
    "..#.....#",
    "#######.#",
    "#######.#",
    "#.....###",
    "#.....#..",
    "#.....#..",
    "#######..",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Icon,
    Restore,
    Minimize,
    Maximize,
    Close,
}

impl Mark {
    pub(super) fn of(item: &Item) -> Option<Self> {
        match item.bitmap {
            1 => Some(Self::Icon),
            2 | 9 => Some(Self::Restore),
            3 | 7 | 11 => Some(Self::Minimize),
            5 | 6 | 8 => Some(Self::Close),
            10 => Some(Self::Maximize),
            _ => None,
        }
    }

    pub(crate) fn number(self) -> u64 {
        match self {
            Self::Icon => 1,
            Self::Close => 8,
            Self::Restore => 9,
            Self::Maximize => 10,
            Self::Minimize => 11,
        }
    }

    pub(super) fn rows(self) -> &'static [&'static str] {
        match self {
            Self::Icon => &[],
            Self::Restore => &RESTORE,
            Self::Minimize => &MINIMIZE,
            Self::Maximize => &MAXIMIZE,
            Self::Close => &CLOSE,
        }
    }
}

pub(super) fn draw_icon(session: &Session, canvas: &Canvas, window: u32, area: Rect) {
    let icon = {
        let windows = session.windows.lock();
        let Some(window) = windows.get(window) else {
            return;
        };
        let class = windows.classes.get(window.class);
        let of_class = class.map_or([0; 2], |class| [class.small_icon, class.icon]);
        [window.small_icon, of_class[0], window.icon, of_class[1]]
            .into_iter()
            .find(|icon| *icon != 0)
    };
    let found = icon.and_then(|icon| session.cursors.get(icon as u32));
    let Some(found) = found else {
        return;
    };
    let Some(look) = Look::of(session, &found) else {
        return;
    };
    let pixels = look.into_pixels();
    canvas.compose(session, area, &pixels, found.width, found.height);
}
