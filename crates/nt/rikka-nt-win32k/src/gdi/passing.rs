use std::marker::PhantomData;

use rikka_nt_shared::MutexGuard;

use super::blits::{Mapping, Picture};
use super::dc::Canvas;
use super::rows::{self, Pattern};
use super::surface::{Format, Paint, RasterOperation, Surface, Writes};
use crate::geometry::{Point, Rect, Region};

#[derive(Clone, Copy, Debug)]
pub(super) struct Grid<'a> {
    area: Rect,
    first: *const u32,
    step: isize,
    pixels: PhantomData<&'a [u32]>,
}

impl<'a> Grid<'a> {
    pub(super) fn of_surface(surface: &'a Surface) -> Option<Self> {
        let step = (surface.stride / size_of::<u32>()) as isize;
        (surface.format == Format::Rgb32).then(|| Self {
            area: surface.bounds(),
            first: surface.row(0).cast_const().cast(),
            step: if surface.is_bottom_up { -step } else { step },
            pixels: PhantomData,
        })
    }

    pub(super) fn of_picture(picture: &'a Picture) -> Self {
        Self {
            area: picture.area,
            first: picture.pixels.as_ptr(),
            step: picture.area.width() as isize,
            pixels: PhantomData,
        }
    }

    fn at(&self, x: i32, y: i32) -> *const u32 {
        let down = (y - self.area.top) as isize * self.step;
        self.first
            .wrapping_offset(down + (x - self.area.left) as isize)
    }

    fn row(&self, y: i32) -> &'a [u32] {
        if !(self.area.top..self.area.bottom).contains(&y) {
            return &[];
        }
        let width = self.area.width() as usize;
        unsafe { std::slice::from_raw_parts(self.at(self.area.left, y), width) }
    }

    fn covers(&self, area: &Rect) -> bool {
        area.is_empty() || self.area.intersection(area) == *area
    }
}

fn copy(surface: &mut Surface, clip: &Region, area: &Rect, source: Grid<'_>, by: Point) {
    for part in clip.parts() {
        let part = part.intersection(area);
        let width = part.width() as usize;
        for y in part.top..part.bottom {
            let from = source.at(part.left + by.x, y + by.y);
            unsafe {
                let to = surface.row(y).cast::<u32>().add(part.left as usize);
                std::ptr::copy_nonoverlapping(from, to, width);
            }
        }
    }
}

pub(super) fn pass(
    surface: &mut Surface,
    clip: &Region,
    mapping: &Mapping,
    source: Grid<'_>,
    mut change: impl FnMut(Point, &[u32], &mut [u32]),
) {
    let target = mapping.target.intersection(&surface.bounds());
    let target = target.intersection(&clip.bounds());
    let by = mapping.way_to_source();
    if let Some(by) = by.filter(|by| source.covers(&target.offset(*by))) {
        surface.change_rows(&target, clip, Writes::All, |at, below| {
            let from = source.at(at.x + by.x, at.y + by.y);
            let row = unsafe { std::slice::from_raw_parts(from, below.len()) };
            change(at, row, below);
        });
        return;
    }
    let first = source.area.left;
    let columns: Vec<usize> = (target.left..target.right)
        .map(|x| usize::try_from(mapping.column_of(x) - first).unwrap_or(usize::MAX))
        .collect();
    let mut gathered = Vec::new();
    surface.change_rows(&target, clip, Writes::All, |at, below| {
        let row = source.row(mapping.line_of(at.y));
        let start = (at.x - target.left) as usize;
        let columns = &columns[start..start + below.len()];
        gathered.clear();
        gathered.extend(
            columns
                .iter()
                .map(|column| row.get(*column).copied().unwrap_or_default()),
        );
        change(at, &gathered, below);
    });
}

pub(super) fn show(
    surface: &mut Surface,
    clip: &Region,
    mapping: &Mapping,
    source: Grid<'_>,
    paint: &Paint,
    operation: RasterOperation,
) {
    if operation == RasterOperation::SOURCE_COPY
        && surface.format == Format::Rgb32
        && let Some(by) = mapping.way_to_source()
    {
        let target = mapping.target.intersection(&surface.bounds());
        let target = target.intersection(&clip.bounds());
        if source.covers(&target.offset(by)) {
            copy(surface, clip, &target, source, by);
            return;
        }
    }
    let mut pattern = Vec::new();
    pass(surface, clip, mapping, source, |at, source, below| {
        let pattern = match paint {
            Paint::Pattern { .. } if operation.uses_pattern() => {
                pattern.clear();
                let columns = (at.x..).take(below.len());
                pattern.extend(columns.map(|x| paint.at(x, at.y).unwrap_or_default()));
                Pattern::Row(&pattern)
            }
            paint => Pattern::Solid(paint.at(at.x, at.y).unwrap_or_default()),
        };
        rows::combine(operation, pattern, source, below);
    });
}

pub(super) fn both<'a>(
    canvas: &'a Canvas,
    from: &'a Canvas,
) -> Option<(MutexGuard<'a, Surface>, MutexGuard<'a, Surface>)> {
    let (first, second) = (&*canvas.surface, &*from.surface);
    let (surface, source) = match (&raw const *first).cmp(&(&raw const *second)) {
        std::cmp::Ordering::Equal => return None,
        std::cmp::Ordering::Less => {
            let surface = first.lock();
            (surface, second.lock())
        }
        std::cmp::Ordering::Greater => {
            let source = second.lock();
            (first.lock(), source)
        }
    };
    (source.format == Format::Rgb32 && !surface.overlaps(&source)).then_some((surface, source))
}
