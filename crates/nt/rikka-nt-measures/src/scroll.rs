//! Scroll bars: their range, page and position, and where their parts lie.

/// `SIF` marks of what a request is about.
pub mod mask {
    pub const RANGE: u32 = 0x01;
    pub const PAGE: u32 = 0x02;
    pub const POSITION: u32 = 0x04;
    pub const DISABLES_IDLE: u32 = 0x08;
    pub const TRACK: u32 = 0x10;
    pub const ALL: u32 = 0x1f;
}

/// `SBDATA`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Bar {
    pub least: i32,
    pub most: i32,
    pub page: i32,
    pub position: i32,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            least: 0,
            most: 100,
            page: 0,
            position: 0,
        }
    }
}

impl Bar {
    /// Takes those of the values `about` names, and keeps the others within
    /// what they allow.
    #[must_use]
    pub fn changed(self, about: u32, wanted: Self) -> Self {
        let mut bar = self;
        if about & mask::RANGE != 0 {
            let is_valid = i64::from(wanted.most) - i64::from(wanted.least) <= i64::from(i32::MAX);
            (bar.least, bar.most) = if is_valid && wanted.most >= wanted.least {
                (wanted.least, wanted.most)
            } else {
                (0, 0)
            };
        }
        if about & mask::PAGE != 0 {
            bar.page = wanted.page;
        }
        if about & mask::POSITION != 0 {
            bar.position = wanted.position;
        }
        let len = i64::from(bar.most) - i64::from(bar.least) + 1;
        bar.page = i64::from(bar.page).clamp(0, len) as i32;
        bar.position = bar.position.clamp(bar.least, bar.last());
        bar
    }

    /// The last position, at which the page ends with the range.
    #[must_use]
    pub fn last(self) -> i32 {
        self.most - (self.page - 1).max(0)
    }

    /// Whether there is nothing to scroll.
    #[must_use]
    pub fn is_idle(self) -> bool {
        self.last() <= self.least
    }

    /// Where the thumb begins and ends on a bar of `len` pixels with arrows of
    /// `arrow` and a thumb of at least `least`; nothing without room for one.
    #[must_use]
    pub fn thumb(self, len: i32, arrow: i32, least: i32) -> Option<(i32, i32)> {
        let room = len - 2 * arrow;
        if self.is_idle() || room <= least {
            return None;
        }
        let whole = i64::from(self.most) - i64::from(self.least) + 1;
        let size = if self.page == 0 {
            arrow.min(room)
        } else {
            ((i64::from(room) * i64::from(self.page) / whole) as i32).max(least)
        };
        let way = i64::from(self.last()) - i64::from(self.least);
        let gone = i64::from(self.position) - i64::from(self.least);
        let start = arrow + (i64::from(room - size) * gone / way) as i32;
        Some((start, start + size))
    }
}
