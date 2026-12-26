use rikka_nt_motion::area::{is_empty, overlap};
use rikka_nt_motion::{Space, Way};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

use rikka_types::Color;
use rikka_vector::{Canvas, Cap, FillRule, Join, Paint, Path, Stroke, Transform};

use super::animation::Moment;
use super::brushes;
use super::outlines::outline_of;
use super::picture::{Contents, Fill, Item, Kept, Picture};
use super::resources::{Resource, kind};
use super::surroundings::{Patch, Surroundings, texels};
use super::transforms::flat_components;

pub(super) fn collect(
    visual: &Resource,
    around: &Surroundings,
    moment: &Moment,
    items: &mut Vec<Item>,
) {
    use super::resources::visual::{OWN, SECOND_OWN};
    let way = visual.reference(SECOND_OWN).map_or(Way::NONE, |view| {
        view_box(&view.read(), around.size, moment)
    });
    for shape in visual.references(OWN) {
        collect_shape(&shape.read(), way, around, moment, items);
    }
}

fn view_box(view: &Resource, size: [f32; 2], moment: &Moment) -> Way {
    const STRETCH: u32 = 2;
    const NONE: i64 = 0;
    const FILL: i64 = 1;
    const UNIFORM_TO_FILL: i64 = 3;
    let [left, top] = view.parts(0, [0.0; 2], moment);
    let part: [f32; 2] = view.parts(1, [0.0; 2], moment);
    if part.iter().any(|len| *len <= 0.0) {
        return Way::offset(-left, -top);
    }
    let ratios = [size[0] / part[0], size[1] / part[1]];
    let scale = match view.integer(STRETCH) {
        Some(NONE) => [1.0; 2],
        Some(FILL) => ratios,
        Some(UNIFORM_TO_FILL) => [ratios[0].max(ratios[1]); 2],
        _ => [ratios[0].min(ratios[1]); 2],
    };
    let shares = [3, 4].map(|property| view.number(property, 0.5, moment));
    let shift = [0, 1].map(|axis| (size[axis] - part[axis] * scale[axis]) * shares[axis]);
    Way::offset(-left, -top)
        .then(Way::scaled(scale[0], scale[1]))
        .then(Way::offset(shift[0], shift[1]))
}

fn collect_shape(
    shape: &Resource,
    way: Way,
    around: &Surroundings,
    moment: &Moment,
    items: &mut Vec<Item>,
) {
    const TRANSFORM: u32 = 0;
    const SHAPES: u32 = 1;
    let own = shape.reference(TRANSFORM).map_or(Way::NONE, |transform| {
        Way::flat(flat_components(&transform.read(), [0.0; 2], moment))
    });
    let way = own.then(way);
    if shape.kind == kind::CONTAINER_SHAPE {
        for inner in shape.references(SHAPES) {
            collect_shape(&inner.read(), way, around, moment, items);
        }
        return;
    }
    collect_sprite(shape, way, around, moment, items);
}

fn collect_sprite(
    shape: &Resource,
    way: Way,
    around: &Surroundings,
    moment: &Moment,
    items: &mut Vec<Item>,
) {
    const FILL: u32 = 1;
    const STROKE: u32 = 2;
    const GEOMETRY: u32 = 3;
    let Some(geometry) = shape.reference(GEOMETRY) else {
        return;
    };
    let geometry = geometry.read();
    let Some(outline) = outline_of(&geometry, moment) else {
        return;
    };
    if let Some(brush) = shape.reference(FILL) {
        let line = Line {
            shape,
            path: &outline.path,
            rule: outline.rule,
            stroke: None,
        };
        line.collect(&brush.read(), way, around, moment, items);
    }
    if let Some(brush) = shape.reference(STROKE) {
        let line = Line {
            shape,
            path: &outline.path,
            rule: outline.rule,
            stroke: Some(StrokeStyle::of(shape, way, moment)),
        };
        line.collect(&brush.read(), way, around, moment, items);
    }
}

struct StrokeStyle {
    width: f32,
    join: Join,
    cap: Cap,
    miter_limit: f32,
    dashes: Vec<f32>,
    dash_offset: f32,
}

impl StrokeStyle {
    fn of(shape: &Resource, way: Way, moment: &Moment) -> Self {
        const KEEPS_WIDTH: u32 = 4;
        const START_CAP: u32 = 6;
        const JOIN: u32 = 8;
        const DASHES: u32 = 9;
        const DASH_OFFSET: u32 = 10;
        const MITER_LIMIT: u32 = 11;
        const WIDTH: u32 = 12;
        let integer = |property: u32| shape.integer(property).unwrap_or(0);
        let mut width = shape.number(WIDTH, 1.0, moment);
        if integer(KEEPS_WIDTH) != 0 {
            width /= way.growth_at([0.0; 2]).max(f32::MIN_POSITIVE);
        }
        let dashes = shape.bytes(DASHES).unwrap_or_default();
        let (dashes, _) = dashes.as_chunks();
        Self {
            width,
            join: match integer(JOIN) {
                1 => Join::Bevel,
                2 => Join::Round,
                _ => Join::Miter,
            },
            cap: match integer(START_CAP) {
                1 | 3 => Cap::Square,
                2 => Cap::Round,
                _ => Cap::Butt,
            },
            miter_limit: shape.number(MITER_LIMIT, 1.0, moment).max(1.0),
            dashes: dashes
                .iter()
                .map(|dash| f32::from_le_bytes(*dash) * width)
                .collect(),
            dash_offset: shape.number(DASH_OFFSET, 0.0, moment) * width,
        }
    }

    fn stroke(&self) -> Stroke<'_> {
        Stroke::new(self.width)
            .join(self.join)
            .cap(self.cap)
            .miter_limit(self.miter_limit)
            .dashed(&self.dashes, self.dash_offset)
    }
}

struct Line<'path> {
    shape: &'path Resource,
    path: &'path Path,
    rule: FillRule,
    stroke: Option<StrokeStyle>,
}

impl Line<'_> {
    fn collect(
        &self,
        brush: &Resource,
        way: Way,
        around: &Surroundings,
        moment: &Moment,
        items: &mut Vec<Item>,
    ) {
        let Some(bounds) = self.path.bounds() else {
            return;
        };
        let reach = self.stroke.as_ref().map_or(0.0, |stroke| {
            stroke.width * stroke.miter_limit.max(std::f32::consts::SQRT_2) / 2.0
        });
        let (origin, size) = (bounds.origin, bounds.size);
        let own = [
            origin.x - reach,
            origin.y - reach,
            origin.x + size.width + reach,
            origin.y + size.height + reach,
        ];
        let [width, height] = around.size;
        let seen = overlap(way.apply_to(own), [0.0, 0.0, width, height]);
        if is_empty(seen) {
            return;
        }
        let density = around.density();
        let area = [
            (seen[0] * density).floor(),
            (seen[1] * density).floor(),
            (seen[2] * density).ceil(),
            (seen[3] * density).ceil(),
        ]
        .map(|edge| edge / density);
        let mask = Fill::picture(self.coverage(way, area, density), area);
        if brush.kind == kind::COLOR_BRUSH {
            let color = brush.parts(0, [0.0; 4], moment);
            items.push(around.shape(Patch {
                mask: Some(mask),
                ..Patch::of_color(area, color)
            }));
            return;
        }
        let inner = Surroundings {
            space: Space::flat(way.flattened_at([0.0; 2])).then(&around.space),
            ..around.clone()
        };
        let filled = [
            origin.x,
            origin.y,
            origin.x + size.width,
            origin.y + size.height,
        ];
        let base = if self.stroke.is_some() { own } else { filled };
        for patch in brushes::patches(brush, base, &inner, moment) {
            let Some(patch) = brushes::placed(patch, way, area) else {
                continue;
            };
            let patch = if patch.mask.is_some() {
                let whole = brushes::flattened(vec![patch], area, density);
                Patch::of_fill(area, whole)
            } else {
                patch
            };
            items.push(around.shape(Patch {
                mask: Some(mask.clone()),
                ..patch
            }));
        }
    }

    fn coverage(&self, way: Way, area: [f32; 4], density: f32) -> Arc<Picture> {
        const MOST_KEPT: usize = 4;
        let (extent, scale) = texels(area, density);
        let [a, b, c, d, x, y] = way
            .then(Way::offset(-area[0], -area[1]))
            .then(Way::scaled(scale[0], scale[1]))
            .flattened_at([0.0; 2]);
        let transform = Transform::new(a, b, c, d, x, y);
        let key = self.key(extent, [a, b, c, d, x, y]);
        let mut kept = self.shape.kept.lock();
        if let Some(known) = kept.iter().find(|known| known.key == key) {
            return known.picture.clone();
        }
        let mut canvas = Canvas::new();
        canvas.begin(extent[0], extent[1]);
        let paint = Paint::Solid(Color::WHITE);
        let drawn = match &self.stroke {
            Some(stroke) => canvas.stroke(self.path, &transform, &stroke.stroke(), &paint),
            None => canvas.fill(self.path, &transform, self.rule, &paint),
        };
        if let Err(error) = drawn {
            tracing::warn!("failed to draw shape: {error}");
        }
        let bytes = canvas.pixels().iter().skip(3).step_by(4).copied().collect();
        let picture = Picture::new(extent, Contents::Coverage(bytes));
        if kept.len() == MOST_KEPT {
            kept.remove(0);
        }
        kept.push(Kept {
            key,
            picture: picture.clone(),
        });
        picture
    }

    fn key(&self, extent: [u32; 2], way: [f32; 6]) -> u64 {
        let mut hasher = DefaultHasher::new();
        extent.hash(&mut hasher);
        way.map(f32::to_bits).hash(&mut hasher);
        for verb in self.path.verbs() {
            (*verb as u8).hash(&mut hasher);
        }
        for point in self.path.points() {
            [point.x.to_bits(), point.y.to_bits()].hash(&mut hasher);
        }
        self.rule.hash(&mut hasher);
        if let Some(stroke) = &self.stroke {
            (stroke.join, stroke.cap).hash(&mut hasher);
            let numbers = [stroke.width, stroke.miter_limit, stroke.dash_offset];
            numbers.map(f32::to_bits).hash(&mut hasher);
            for dash in &stroke.dashes {
                dash.to_bits().hash(&mut hasher);
            }
        }
        hasher.finish()
    }
}

pub(super) fn covered(
    clip: &Resource,
    geometry: &Resource,
    around: &Surroundings,
    moment: &Moment,
) -> Option<(Arc<Picture>, [f32; 4])> {
    const TRANSFORM: u32 = 1;
    let outline = outline_of(geometry, moment)?;
    let turned = clip.reference(TRANSFORM).map_or(Way::NONE, |transform| {
        Way::flat(flat_components(&transform.read(), around.size, moment))
    });
    let way = turned.then(around.way());
    let bounds = outline.path.bounds()?;
    let own = [
        bounds.origin.x,
        bounds.origin.y,
        bounds.origin.x + bounds.size.width,
        bounds.origin.y + bounds.size.height,
    ];
    let seen = overlap(way.apply_to(own), around.room);
    let area = [
        seen[0].floor(),
        seen[1].floor(),
        seen[2].ceil(),
        seen[3].ceil(),
    ];
    if is_empty(area) {
        return None;
    }
    let line = Line {
        shape: clip,
        path: &outline.path,
        rule: outline.rule,
        stroke: None,
    };
    Some((line.coverage(way, area, 1.0), area))
}
