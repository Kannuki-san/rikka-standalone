use crate::gdi::LogFont;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Screen {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) refresh: u32,
}

impl Screen {
    pub(crate) fn hertz(&self) -> u32 {
        self.refresh.div_ceil(MILLIHERTZ)
    }
}

pub(crate) const MILLIHERTZ: u32 = 1000;

const TITLE_FACE: &str = "Yu Gothic UI";
const TITLE_FONT_HEIGHT: i32 = -12;

pub(crate) const METRIC_COUNT: usize = 0x60;

const HAS_MOUSE: usize = 19;
const FRAME: i32 = 4;

pub(crate) fn system_metrics(screen: Screen) -> [i32; METRIC_COUNT] {
    let Screen { width, height, .. } = screen;
    let mut metrics = [0; METRIC_COUNT];
    for (index, value) in [
        (0, width),
        (1, height),
        (2, 17),
        (3, 17),
        (4, 23),
        (5, 1),
        (6, 1),
        (7, 3),
        (8, 3),
        (9, 17),
        (10, 17),
        (11, 32),
        (12, 32),
        (13, 32),
        (14, 32),
        (15, 20),
        (16, width),
        (17, height - 23),
        (HAS_MOUSE, 1),
        (20, 17),
        (21, 17),
        (28, 136),
        (29, 39),
        (30, 36),
        (31, 22),
        (32, 4),
        (33, 4),
        (34, 136),
        (35, 39),
        (36, 4),
        (37, 4),
        (38, 75),
        (39, 75),
        (40, 0),
        (43, 5),
        (45, 2),
        (46, 2),
        (47, 160),
        (48, 28),
        (49, 16),
        (50, 16),
        (51, 23),
        (52, 22),
        (53, 22),
        (54, 19),
        (55, 19),
        (56, 8),
        (57, 160),
        (58, 28),
        (59, width + 4),
        (60, height + 4),
        (61, width + 16),
        (62, height + 16),
        (68, 4),
        (69, 4),
        (71, 15),
        (72, 15),
        (75, 1),
        (76, 0),
        (77, 0),
        (78, width),
        (79, height),
        (80, 1),
        (81, 1),
        (83, 1),
        (84, 1),
        (91, 0),
        (92, 4),
    ] {
        metrics[index] = value;
    }
    metrics
}

pub(crate) const RESOLUTION_METRICS: [usize; 30] = [
    2, 3, 4, 9, 10, 11, 12, 13, 14, 15, 20, 21, 30, 31, 32, 33, 34, 35, 38, 39, 49, 50, 51, 52, 53,
    54, 55, 71, 72, 92,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Dots(pub(crate) u16);

impl Dots {
    pub(crate) fn scale(self, length: i32) -> i32 {
        scaled(length, self.0.into())
    }

    pub(crate) fn metric(self, index: usize, value: i32) -> i32 {
        const LINE: i32 = 1;
        match index {
            4 | 15 | 51 => self.scale(value - LINE) + LINE,
            13 | 14 => match self.0 {
                0..144 => 32,
                144..192 => 48,
                192..288 => 64,
                288..384 => 96,
                _ => 128,
            },
            32 | 33 => self.scale(LINE) + value - LINE,
            34 | 35 => {
                let frame = 2 * (self.scale(FRAME) + self.metric(32, FRAME));
                let inner = value - 4 * FRAME;
                let caption = if index == 35 { LINE } else { 0 };
                frame + self.scale(inner - caption) + caption
            }
            71 | 72 => (self.scale(value) + 1) / 2 * 2 - 1,
            _ => self.scale(value),
        }
    }

    pub(crate) fn title_font(self) -> LogFont {
        LogFont::new(self.scale(TITLE_FONT_HEIGHT), TITLE_FACE)
    }
}

pub(crate) fn scaled(length: i32, dots_per_inch: i32) -> i32 {
    (length * dots_per_inch + 48 * length.signum()) / 96
}
