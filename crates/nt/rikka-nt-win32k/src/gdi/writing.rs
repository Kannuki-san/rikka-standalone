use std::ops::Range;

use rikka_nt_kernel::subsystem::User;
use rikka_simd::{Level, Simd};
use rikka_types::Point as Spot;
use rikka_vector::{Path, Transform};
use smallvec::SmallVec;

use super::dc::{Attributes, Canvas, rounded};
use super::figures::{fill_turned, is_tracing, trace};
use super::font::{Font, Glyph, Mask};
use super::session;
use super::shapes::{self, FillRule, spot};
use super::surface::{Paint, RasterOperation, Surface, Writes};
use super::tint::Tint;
use super::typography::read_units;
use crate::geometry::{Point, Rect};
use crate::session::Session;

const OPTION_OPAQUE: u32 = 0x0002;
const OPTION_CLIPPED: u32 = 0x0004;
const OPTION_GLYPH_INDEX: u32 = 0x0010;
const OPTION_PAIRS: u32 = 0x2000;

const ALIGN_UPDATE_POSITION: u32 = 0x01;
const ALIGN_HORIZONTAL: u32 = 0x06;
const ALIGN_RIGHT: u32 = 0x02;
const ALIGN_CENTER: u32 = 0x06;
const ALIGN_VERTICAL: u32 = 0x18;
const ALIGN_BOTTOM: u32 = 0x08;
const ALIGN_BASELINE: u32 = 0x18;

const USUAL_LEN: usize = 48;

struct Line<'t> {
    font: &'t Font,
    glyphs: SmallVec<[(Glyph, i32); USUAL_LEN]>,
    width: i32,
}

fn for_each_glyph(
    font: &Font,
    units: &[u16],
    options: u32,
    mut tell: impl FnMut(Glyph, i32, Range<usize>),
) {
    if options & OPTION_GLYPH_INDEX != 0 {
        for (index, unit) in units.iter().enumerate() {
            let glyph = font.glyph_by_id(*unit);
            tell(glyph, font.advance(glyph), index..index + 1);
        }
        return;
    }
    let mut at = 0;
    for letter in char::decode_utf16(units.iter().copied()) {
        let letter = letter.unwrap_or(char::REPLACEMENT_CHARACTER);
        let (glyph, advance) = font.letter(letter);
        let end = at + letter.len_utf16();
        tell(glyph, advance, at..end);
        at = end;
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn text_out(
    dc: u32,
    x: i32,
    y: i32,
    options: u32,
    rect: User<Rect>,
    text: User<u16>,
    count: u32,
    advances: User<i32>,
    _code_page: u32,
) -> bool {
    let Some(units) = read_units(text, count) else {
        return false;
    };
    let rect = match rect.given().map(User::read) {
        Some(Ok(rect)) => Some(rect),
        Some(Err(_)) => return false,
        None => None,
    };
    let step = if options & OPTION_PAIRS != 0 { 2 } else { 1 };
    let advances = match advances.given() {
        Some(advances) => match advances.read_all(units.len() * step) {
            Ok(advances) => Some(advances),
            Err(_) => return false,
        },
        None => None,
    };
    tracing::trace!(
        x,
        y,
        options,
        ?rect,
        text = String::from_utf16_lossy(&units),
        ?advances,
        "text out"
    );
    let Some(session) = session() else {
        return false;
    };
    let gdi = &session.gdi;
    let is_traced = is_tracing(dc);
    let canvas = if is_traced {
        None
    } else {
        gdi.canvas(session, dc)
    };
    let drawing = match &canvas {
        Some(canvas) => Some(canvas.attributes),
        None => gdi.attributes(dc),
    };
    let Some(drawing) = drawing else {
        return false;
    };
    let Some(font) = gdi.font_for(&drawing) else {
        return false;
    };
    let (across, _) = font.units();
    let scaled = |len: i32| (len as f32 * across).round() as i32;
    let spacing = Spacing::new(&drawing);
    let mut line = Line {
        font: &font,
        width: 0,
        glyphs: SmallVec::with_capacity(units.len()),
    };
    for_each_glyph(&font, &units, options, |glyph, advance, place| {
        let width = match &advances {
            Some(given) => scaled(place.map(|index| given[index * step]).sum()),
            None => match spacing.after(units[place.start]) {
                0 => advance,
                extra => advance + scaled(extra),
            },
        };
        line.glyphs.push((glyph, width));
        line.width += width;
    });
    let start = if drawing.alignment & ALIGN_UPDATE_POSITION != 0 {
        drawing.position
    } else {
        Point { x, y }
    };
    if is_traced {
        let pen = line.pen(&drawing, spot(drawing.to_device(start)));
        trace(dc, &line.outline(pen));
    }
    if let Some(mut canvas) = canvas {
        canvas.backdrop(session, rect, options);
        if let Some(rect) = rect
            && options & OPTION_CLIPPED != 0
        {
            canvas.clip.clip(&canvas.place(rect));
        }
        let pen = line.pen(&drawing, spot(canvas.place_point(start)));
        canvas.show_line(session, &line, pen);
    }
    if drawing.alignment & ALIGN_UPDATE_POSITION != 0 {
        let gone = (line.width as f32 / across).round() as i32;
        let _ = drawing.set_position(Point {
            x: start.x + gone,
            y: start.y,
        });
    }
    true
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Spacing {
    letters: i32,
    spaces: i32,
}

impl Spacing {
    pub(super) fn new(drawing: &Attributes) -> Self {
        let (extra, count) = drawing.justification;
        Self {
            letters: drawing.text_extra,
            spaces: if count > 0 { extra / count } else { 0 },
        }
    }

    pub(super) fn after(&self, unit: u16) -> i32 {
        const SPACE: u16 = 0x20;
        if unit == SPACE {
            self.letters + self.spaces
        } else {
            self.letters
        }
    }
}

impl Line<'_> {
    fn pen(&self, drawing: &Attributes, at: Spot) -> Spot {
        let line = &self.font.line;
        let along = match drawing.alignment & ALIGN_HORIZONTAL {
            ALIGN_RIGHT => -self.width,
            ALIGN_CENTER => -self.width / 2,
            _ => 0,
        };
        let down = match drawing.alignment & ALIGN_VERTICAL {
            ALIGN_BASELINE => 0,
            ALIGN_BOTTOM => -line.descent,
            _ => line.ascent,
        };
        let by = self.font.turned(Spot::new(along as f32, down as f32));
        Spot::new(at.x + by.x, at.y + by.y)
    }

    fn outline(&self, pen: Spot) -> Path {
        let mut path = Path::new();
        let mut gone = 0;
        for (glyph, width) in &self.glyphs {
            let by = self.font.turned(Spot::new(gone as f32, 0.0));
            let way = Transform::translate(pen.x + by.x, pen.y + by.y);
            let glyph = self.font.outline(*glyph).transformed(&way);
            shapes::append(&mut path, &glyph, false);
            gone += width;
        }
        path
    }
}

impl Canvas {
    fn backdrop(&self, session: &Session, rect: Option<Rect>, options: u32) {
        if let Some(rect) = rect
            && options & OPTION_OPAQUE != 0
        {
            let paint = Paint::Solid(self.attributes.background);
            if self.attributes.is_turned() {
                fill_turned(session, self, rect, &paint, RasterOperation::PATTERN_COPY);
            } else {
                let area = self.place(rect);
                self.fill(session, area, &paint, RasterOperation::PATTERN_COPY);
            }
        }
    }

    fn fill_beside(&self, font: &Font, pen: Spot, rect: Rect, color: u32) -> Rect {
        let paint = Paint::Solid(color);
        if font.is_upright() {
            let area = rect.offset(rounded(pen));
            self.lay(area, &paint, RasterOperation::PATTERN_COPY);
            return area;
        }
        let corners = super::dc::corners(rect).map(|corner| {
            let by = font.turned(spot(corner));
            Spot::new(pen.x + by.x, pen.y + by.y)
        });
        let contour = shapes::Contour {
            points: corners.to_vec(),
            is_closed: true,
        };
        let runs = shapes::runs(&[contour], FillRule::Winding, shapes::ALL_ROWS);
        let mut touched = Rect::default();
        for run in runs {
            self.lay(run, &paint, RasterOperation::PATTERN_COPY);
            touched = touched.union(&run);
        }
        touched
    }

    fn show_line(&self, session: &Session, line: &Line<'_>, pen: Spot) {
        const LINE_PART: i32 = 16;
        let font = line.font;
        let attributes = &self.attributes;
        let whole = Rect::new(0, -font.line.ascent, line.width, font.line.descent);
        let mut touched = Rect::default();
        if attributes.is_opaque && !line.glyphs.is_empty() {
            touched = self.fill_beside(font, pen, whole, attributes.background);
        }
        touched = touched.union(&if font.is_upright() {
            self.write(font, &line.glyphs, rounded(pen), attributes.text)
        } else {
            self.write_turned(line, pen, attributes.text)
        });
        let thickness = (font.height() / LINE_PART).max(1);
        for (is_drawn, y) in [
            (font.wanted.is_underlined != 0, font.line.descent / 3),
            (font.wanted.is_struck_out != 0, -font.line.ascent / 3),
        ] {
            if is_drawn {
                let stroke = Rect::from_size(0, y.max(-font.line.ascent), line.width, thickness);
                touched = touched.union(&self.fill_beside(font, pen, stroke, attributes.text));
            }
        }
        self.touched(session, touched);
    }

    fn write_turned(&self, line: &Line<'_>, pen: Spot, color: u32) -> Rect {
        let mut gone = 0;
        let places = line.glyphs.iter().map(|(glyph, width)| {
            let by = line.font.turned(Spot::new(gone as f32, 0.0));
            gone += width;
            let at = rounded(Spot::new(pen.x + by.x, pen.y + by.y));
            (line.font.mask(*glyph), at)
        });
        self.stamp_all(places, color)
    }

    fn stamp_all<'m>(&self, places: impl Iterator<Item = (&'m Mask, Point)>, color: u32) -> Rect {
        let mut surface = self.surface.lock();
        rikka_simd::dispatch!(Level::detect(), simd => {
            let tint = Tint::new(simd, color);
            let mut touched = Rect::default();
            for (mask, pen) in places {
                touched = touched.union(&self.stamp(&mut surface, mask, pen, &tint));
            }
            touched
        })
    }

    #[inline(always)]
    fn stamp<S: Simd>(
        &self,
        surface: &mut Surface,
        mask: &Mask,
        pen: Point,
        tint: &Tint<S>,
    ) -> Rect {
        let (left, top) = (pen.x + mask.left, pen.y - mask.top);
        let area = Rect::from_size(left, top, mask.width, mask.height);
        surface.change_rows(
            &area,
            &self.clip,
            Writes::Changed,
            #[inline(always)]
            |at, row| {
                let start = ((at.y - top) * mask.width + (at.x - left)) as usize;
                tint.lay(&mask.coverage[start..], row);
            },
        );
        area
    }
}

impl Canvas {
    fn write(&self, font: &Font, glyphs: &[(Glyph, i32)], pen: Point, color: u32) -> Rect {
        let mut pen_x = pen.x;
        let places = glyphs.iter().map(|&(glyph, width)| {
            let at = Point { x: pen_x, y: pen.y };
            pen_x += width;
            (font.mask(glyph), at)
        });
        self.stamp_all(places, color)
    }

    pub(crate) fn label(
        &self,
        session: &Session,
        font: &Font,
        at: Point,
        text: &str,
        color: u32,
        shows_keys: bool,
    ) {
        let baseline = at.y + font.line.ascent;
        let mut glyphs = Vec::new();
        let mut pen_x = at.x;
        let mut touched = Rect::default();
        for (letter, is_key) in without_marks(text) {
            let (glyph, width) = font.letter(letter);
            if is_key && shows_keys {
                let line = Rect::from_size(pen_x, baseline + 1, width, 1);
                let paint = Paint::Solid(color);
                self.fill(session, line, &paint, RasterOperation::PATTERN_COPY);
            }
            glyphs.push((glyph, width));
            pen_x += width;
        }
        let pen = Point {
            x: at.x,
            y: baseline,
        };
        touched = touched.union(&self.write(font, &glyphs, pen, color));
        self.touched(session, touched);
    }
}

pub(crate) fn without_marks(text: &str) -> Vec<(char, bool)> {
    let mut letters = Vec::new();
    let mut rest = text.chars();
    while let Some(letter) = rest.next() {
        match letter {
            '&' => {
                if let Some(next) = rest.next() {
                    letters.push((next, next != '&'));
                }
            }
            letter => letters.push((letter, false)),
        }
    }
    letters
}

pub(crate) fn label_width(font: &Font, text: &str) -> i32 {
    without_marks(text)
        .iter()
        .map(|(letter, _)| font.letter(*letter).1)
        .sum()
}
