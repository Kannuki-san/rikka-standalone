use crate::colors::SYSTEM_COLORS;
use crate::gdi::{Font, LogFont, fonts, from_color_ref};
use crate::geometry::Rect;
use crate::metrics::{Screen, system_metrics};
use crate::session::Session;

const WINDOW: usize = 5;
const FACE: usize = 15;
const SHADOW: usize = 16;
const GRAY_TEXT: usize = 17;
const TEXT: usize = 18;
const HIGHLIGHT: usize = 20;
const DARK_SHADOW: usize = 21;
const LIGHT: usize = 22;

const BLACK: u32 = 0xff00_0000;
const WHITE: u32 = 0xffff_ffff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Normal,
    Pushed,
    Inactive,
}

impl State {
    fn of(number: u16) -> Self {
        match number {
            1 => Self::Pushed,
            3 => Self::Inactive,
            _ => Self::Normal,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mark {
    is_checked: bool,
    is_filled: bool,
    is_inactive: bool,
}

impl Mark {
    fn of(number: u16) -> Self {
        Self {
            is_checked: matches!(number, 1 | 3 | 4),
            is_filled: number < 2,
            is_inactive: number == 4,
        }
    }

    fn inside(self) -> usize {
        if self.is_filled { WINDOW } else { FACE }
    }

    fn ink(self) -> usize {
        if self.is_inactive { SHADOW } else { TEXT }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    CaptionButton(char, State),
    SizeGrip,
    VerticalArrow(char, State),
    HorizontalArrow(char, State),
    MenuSign(char),
    RadioMask,
    Check(Mark),
    Radio(Mark),
}

impl Part {
    fn of(number: u16) -> Option<Self> {
        let state = |first| State::of(number - first);
        let mark = |first| Mark::of(number - first);
        Some(match number {
            0x00..0x04 => Self::CaptionButton('r', state(0)),
            0x0e..0x12 => Self::CaptionButton('1', state(0x0e)),
            0x16..0x1a => Self::CaptionButton('0', state(0x16)),
            0x1a..0x1e => Self::CaptionButton('2', state(0x1a)),
            0x1e..0x22 => Self::CaptionButton('s', state(0x1e)),
            0x2d => Self::SizeGrip,
            0x2e..0x32 => Self::VerticalArrow('5', state(0x2e)),
            0x32..0x36 => Self::VerticalArrow('6', state(0x32)),
            0x36..0x3a => Self::HorizontalArrow('4', state(0x36)),
            0x3a..0x3e => Self::HorizontalArrow('3', state(0x3a)),
            0x3e => Self::MenuSign('8'),
            0x3f => Self::MenuSign('a'),
            0x40 => Self::MenuSign('h'),
            0x47 => Self::RadioMask,
            0x48..0x4d => Self::Check(mark(0x48)),
            0x4d..0x52 => Self::Radio(mark(0x4d)),
            0x52..0x57 => Self::Check(mark(0x52)),
            _ => return None,
        })
    }

    fn size(self) -> (i32, i32) {
        const MARK_SIZE: i32 = 13;
        let metrics = system_metrics(Screen::default());
        match self {
            Self::CaptionButton(..) => (metrics[30] - 2, metrics[31] - 4),
            Self::SizeGrip | Self::VerticalArrow(..) => (metrics[2], metrics[20]),
            Self::HorizontalArrow(..) => (metrics[21], metrics[3]),
            Self::MenuSign(_) => (metrics[71], metrics[72]),
            Self::RadioMask | Self::Check(_) | Self::Radio(_) => (MARK_SIZE, MARK_SIZE),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Picture {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) pixels: Vec<u32>,
}

fn color(index: usize) -> u32 {
    let known = Session::current().map(|session| session.system_color(index));
    from_color_ref(known.unwrap_or(SYSTEM_COLORS[index]))
}

fn within(area: Rect, by: i32) -> Rect {
    area.inset(Rect::new(by, by, by, by))
}

impl Picture {
    fn new((width, height): (i32, i32), color: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![color; (width * height) as usize],
        }
    }

    fn put(&mut self, x: i32, y: i32, color: u32) {
        if (0..self.width).contains(&x) && (0..self.height).contains(&y) {
            self.pixels[(y * self.width + x) as usize] = color;
        }
    }

    fn fill(&mut self, area: Rect, color: u32) {
        for y in area.top..area.bottom {
            for x in area.left..area.right {
                self.put(x, y, color);
            }
        }
    }

    fn edge(&mut self, area: Rect, first: u32, last: u32) {
        for x in area.left..area.right {
            self.put(x, area.top, first);
            self.put(x, area.bottom - 1, last);
        }
        for y in area.top..area.bottom {
            if y < area.bottom - 1 {
                self.put(area.left, y, first);
            }
            self.put(area.right - 1, y, last);
        }
    }

    fn whole(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    fn sign(&mut self, letter: char, area: Rect, color: u32) {
        let font = signs(area.height().min(area.width()));
        let glyph = font.glyph(letter);
        let mask = font.mask(glyph);
        let left = area.left + (area.width() - font.advance(glyph)) / 2 + mask.left;
        let top = area.top + (area.height() - font.height()) / 2 + font.line.ascent - mask.top;
        for y in 0..mask.height {
            for x in 0..mask.width {
                if mask.coverage[(y * mask.width + x) as usize] >= 0x80 {
                    self.put(left + x, top + y, color);
                }
            }
        }
    }

    fn button(&mut self, letter: char, state: State) {
        let whole = self.whole();
        self.fill(whole, color(FACE));
        if state == State::Pushed {
            self.edge(whole, color(SHADOW), color(SHADOW));
        } else {
            self.edge(whole, color(LIGHT), color(DARK_SHADOW));
            self.edge(within(whole, 1), color(HIGHLIGHT), color(SHADOW));
        }
        let place = within(whole, 2);
        match state {
            State::Normal => self.sign(letter, place, color(TEXT)),
            State::Pushed => {
                let place = Rect::new(
                    place.left + 1,
                    place.top + 1,
                    place.right + 1,
                    place.bottom + 1,
                );
                self.sign(letter, place, color(TEXT));
            }
            State::Inactive => self.sign(letter, place, color(GRAY_TEXT)),
        }
    }

    fn check(&mut self, mark: Mark) {
        let whole = self.whole();
        self.fill(whole, color(mark.inside()));
        self.edge(whole, color(SHADOW), color(HIGHLIGHT));
        self.edge(within(whole, 1), color(DARK_SHADOW), color(LIGHT));
        if mark.is_checked {
            self.sign('b', whole, color(mark.ink()));
        }
    }

    fn radio(&mut self, shade: impl Fn(u8) -> Option<u32>) {
        for (y, row) in RADIO.iter().enumerate() {
            for (x, letter) in row.bytes().enumerate() {
                if let Some(color) = shade(letter) {
                    self.put(x as i32, y as i32, color);
                }
            }
        }
    }
}

const RADIO: [&str; 12] = [
    "    ssss    ",
    "  ssddddss  ",
    " sdd....dlh ",
    " sd......lh ",
    "sd...oo...lh",
    "sd..oooo..lh",
    "sd..oooo..lh",
    "sd...oo...lh",
    " sd......lh ",
    " sll....llh ",
    "  hhllllhh  ",
    "    hhhh    ",
];

fn radio_shade(mark: Mark, letter: u8) -> Option<u32> {
    let index = match letter {
        b's' => SHADOW,
        b'd' => DARK_SHADOW,
        b'l' => LIGHT,
        b'h' => HIGHLIGHT,
        b'o' if mark.is_checked => mark.ink(),
        b'o' | b'.' => mark.inside(),
        _ => return None,
    };
    Some(color(index))
}

fn signs(height: i32) -> std::sync::Arc<Font> {
    fonts().realize(LogFont::new(height, "Marlett"))
}

pub(crate) fn size(number: u16) -> Option<(i32, i32)> {
    Part::of(number).map(Part::size)
}

pub(crate) fn picture(number: u16) -> Option<Picture> {
    let part = Part::of(number)?;
    let mut picture = Picture::new(part.size(), color(FACE));
    let whole = picture.whole();
    match part {
        Part::CaptionButton(letter, state)
        | Part::VerticalArrow(letter, state)
        | Part::HorizontalArrow(letter, state) => picture.button(letter, state),
        Part::SizeGrip => {
            picture.sign('o', whole, color(HIGHLIGHT));
            picture.sign('p', whole, color(SHADOW));
        }
        Part::MenuSign(letter) => {
            picture.fill(whole, WHITE);
            picture.sign(letter, whole, BLACK);
        }
        Part::RadioMask => {
            picture.fill(whole, WHITE);
            picture.radio(|letter| (letter != b' ').then_some(BLACK));
        }
        Part::Check(mark) => picture.check(mark),
        Part::Radio(mark) => {
            picture.fill(whole, BLACK);
            picture.radio(|letter| radio_shade(mark, letter));
        }
    }
    Some(picture)
}
