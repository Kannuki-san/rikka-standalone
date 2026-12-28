use std::ops::Range;

use rikka_nt_kernel::subsystem::User;

use super::dc::Canvas;
use super::draw::draw;
use super::surface::Surface;
use super::table::{Gdi, GdiObject};
use crate::geometry::{Rect, Region};
use crate::session::Session;

const MAGIC: u32 = 0x4472_7753;
const MOST_WORDS: usize = 0x1_0000;

mod command {
    pub(super) const SET_TARGET: u32 = 0;
    pub(super) const SET_SOURCE: u32 = 1;
    pub(super) const DRAW_PICTURE: u32 = 9;
}

mod option {
    pub(super) const TILES: u32 = 0x02;
    pub(super) const HAS_ALPHA: u32 = 0x04;
    pub(super) const HAS_KEY: u32 = 0x08;
    pub(super) const MIRRORS: u32 = 0x10;
    pub(super) const KEEPS_SIZE: u32 = 0x20;
}

#[derive(Clone, Copy, Debug)]
struct Margins {
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
}

#[derive(Clone, Copy, Debug)]
struct Picture {
    target: Rect,
    source: Rect,
    options: u32,
    margins: Margins,
    key: u32,
}

struct Words<'a>(std::slice::Iter<'a, u32>);

impl Words<'_> {
    fn next(&mut self) -> Option<u32> {
        self.0.next().copied()
    }

    fn number(&mut self) -> Option<i32> {
        self.next().map(|word| word as i32)
    }

    fn rect(&mut self) -> Option<Rect> {
        Some(Rect {
            left: self.number()?,
            top: self.number()?,
            right: self.number()?,
            bottom: self.number()?,
        })
    }

    fn picture(&mut self) -> Option<Picture> {
        Some(Picture {
            target: self.rect()?,
            source: self.rect()?,
            options: self.next()?,
            margins: Margins {
                left: self.number()?,
                right: self.number()?,
                top: self.number()?,
                bottom: self.number()?,
            },
            key: self.next()?,
        })
    }
}

pub(crate) fn draw_stream(dc: u32, len: u32, stream: User<u32>) -> bool {
    let Ok(words) = stream.read_all((len as usize / size_of::<u32>()).min(MOST_WORDS)) else {
        return false;
    };
    draw(dc, |session, gdi, canvas| {
        let mut words = Words(words.iter());
        words.next() == Some(MAGIC) && obey(session, gdi, &canvas, &mut words).is_some()
    })
}

fn obey(session: &Session, gdi: &Gdi, canvas: &Canvas, words: &mut Words<'_>) -> Option<()> {
    let mut clip = canvas.clip.clone();
    let mut source = None;
    while let Some(command) = words.next() {
        match command {
            command::SET_TARGET => {
                let _dc = words.next()?;
                clip = canvas.clip.clone();
                clip.clip(&canvas.place(words.rect()?).normalized());
            }
            command::SET_SOURCE => {
                let GdiObject::Bitmap(bitmap) = gdi.get(words.next()?)? else {
                    return None;
                };
                source = Some(bitmap.surface);
            }
            command::DRAW_PICTURE => {
                let picture = words.picture()?;
                let source = source.as_ref()?.lock();
                let target = canvas.place(picture.target);
                paint(&mut canvas.surface.lock(), &clip, target, &source, &picture);
                canvas.touched(session, target.normalized());
            }
            command => {
                tracing::debug!(command, "unknown command in drawing stream");
                return None;
            }
        }
    }
    Some(())
}

#[derive(Debug)]
struct Along {
    target: i32,
    source: Vec<i32>,
}

impl Along {
    fn new(target: i32, len: i32, source: Range<i32>, ends: (i32, i32), tiles: bool) -> Self {
        let source_len = source.end - source.start;
        let (first, last) = ends;
        let (first, last) = if first + last > len {
            let first = first * len / (first + last).max(1);
            (first, len - first)
        } else {
            (first, last)
        };
        let middle = len - first - last;
        let source_middle = (source_len - ends.0 - ends.1).max(0);
        let place = |at: i32| {
            let at = if at < first {
                at
            } else if at >= len - last {
                source_len - (len - at)
            } else if source_middle == 0 {
                ends.0.min(source_len - 1)
            } else if tiles {
                ends.0 + (at - first) % source_middle
            } else {
                ends.0 + (at - first) * source_middle / middle
            };
            source.start + at.clamp(0, (source_len - 1).max(0))
        };
        Self {
            target,
            source: (0..len.max(0)).map(place).collect(),
        }
    }

    fn at(&self, position: i32) -> i32 {
        self.source[(position - self.target) as usize]
    }
}

fn paint(surface: &mut Surface, clip: &Region, target: Rect, source: &Surface, picture: &Picture) {
    let has = |option: u32| picture.options & option != 0;
    let mirrors = has(option::MIRRORS) != (target.width() < 0);
    let mut target = target.normalized();
    let from = picture.source.intersection(&source.bounds());
    let mut margins = picture.margins;
    if from.is_empty() || target.is_empty() {
        return;
    }
    if has(option::KEEPS_SIZE) {
        target.right = target.right.min(target.left + from.width());
        target.bottom = target.bottom.min(target.top + from.height());
        margins = Margins {
            left: target.width(),
            right: 0,
            top: target.height(),
            bottom: 0,
        };
    }
    let tiles = has(option::TILES);
    let columns = Along::new(
        target.left,
        target.width(),
        from.left..from.right,
        (margins.left, margins.right),
        tiles,
    );
    let rows = Along::new(
        target.top,
        target.height(),
        from.top..from.bottom,
        (margins.top, margins.bottom),
        tiles,
    );
    for part in clip.parts() {
        let part = part.intersection(&target).intersection(&surface.bounds());
        for y in part.top..part.bottom {
            let from_y = rows.at(y);
            let row = source.row32(from_y);
            for x in part.left..part.right {
                let across = if mirrors {
                    target.left + target.right - 1 - x
                } else {
                    x
                };
                let from_x = columns.at(across);
                let above =
                    row.map_or_else(|| source.read(from_x, from_y), |row| row[from_x as usize]);
                if has(option::HAS_KEY) && above & 0xff_ffff == picture.key & 0xff_ffff {
                    continue;
                }
                if !has(option::HAS_ALPHA) {
                    surface.write(x, y, above);
                } else if above >> 24 != 0 {
                    let below = surface.read(x, y);
                    surface.write(x, y, over(above, below));
                }
            }
        }
    }
}

fn over(above: u32, below: u32) -> u32 {
    const PAIRS: u32 = 0x00ff_00ff;
    let cover = 255 - (above >> 24);
    if cover == 0 {
        return above;
    }
    let scale = |pair: u32| {
        let product = pair * cover + 0x0080_0080;
        (product + (product >> 8 & PAIRS)) >> 8 & PAIRS
    };
    let below = scale(below & PAIRS) | scale(below >> 8 & PAIRS) << 8;
    above.saturating_add(below)
}
