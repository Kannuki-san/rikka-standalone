use rikka_nt_motion::area::{EVERYWHERE, around, is_empty, overlap};
use rikka_nt_motion::{Space, Way};
use std::sync::Arc;

use super::picture::{Blend, Clip, Fill, Item, Picture, Shape};
use super::resources::Node;

pub(super) struct Tree {
    pub(super) root: Node,
    pub(super) room: [u32; 2],
}

#[derive(Clone)]
pub(super) struct Surroundings {
    pub(super) space: Space,
    pub(super) size: [f32; 2],
    pub(super) room: [f32; 4],
    pub(super) clip: [f32; 4],
    pub(super) clips: Arc<[Clip]>,
    pub(super) is_nearest: bool,
    pub(super) is_hard: bool,
    pub(super) tree: Option<Arc<Tree>>,
    pub(super) from_tree: Space,
}

#[derive(Clone, Debug)]
pub(super) struct Patch {
    pub(super) area: [f32; 4],
    pub(super) color: [f32; 4],
    pub(super) paint: Option<Fill>,
    pub(super) mask: Option<Fill>,
    pub(super) is_nearest: Option<bool>,
}

impl Patch {
    pub(super) fn of_color(area: [f32; 4], [r, g, b, alpha]: [f32; 4]) -> Self {
        Self {
            area,
            color: [r * alpha, g * alpha, b * alpha, alpha],
            paint: None,
            mask: None,
            is_nearest: None,
        }
    }

    pub(super) fn of_fill(area: [f32; 4], paint: Fill) -> Self {
        Self {
            paint: Some(paint),
            ..Self::of_color(area, [1.0; 4])
        }
    }

    pub(super) fn into_fill(self, area: [f32; 4]) -> Option<Fill> {
        let is_plain = self.area == area && self.color == [1.0; 4] && self.mask.is_none();
        if is_plain { self.paint } else { None }
    }
}

impl Surroundings {
    pub(super) fn of_target(space: Space, size: [f32; 2], room: [f32; 4]) -> Self {
        Self {
            space,
            size,
            room,
            clip: EVERYWHERE,
            clips: Arc::default(),
            is_nearest: false,
            is_hard: false,
            tree: None,
            from_tree: Space::NONE,
        }
    }

    pub(super) fn of_tree(tree: Arc<Tree>) -> Self {
        let size = tree.room.map(|side| side as f32);
        Self {
            tree: Some(tree),
            ..Self::of_target(Space::NONE, size, [0.0, 0.0, size[0], size[1]])
        }
    }

    pub(super) fn way(&self) -> Way {
        self.space.plane()
    }

    pub(super) fn density(&self) -> f32 {
        const LEAST: f32 = 1.0 / 16.0;
        const MOST: f32 = 8.0;
        let growth = self.way().growth_at(self.size.map(|side| side / 2.0));
        if growth.is_finite() {
            growth.clamp(LEAST, MOST)
        } else {
            1.0
        }
    }

    pub(super) fn cut(&mut self, area: [f32; 4], radii: [[f32; 2]; 4]) {
        let is_round = radii.as_flattened().iter().any(|radius| *radius > 0.0);
        let way = self.way();
        self.clip = overlap(self.clip, way.apply_to(area));
        if way.is_upright() && !is_round {
            return;
        }
        if let Some(way) = way.inverted() {
            let clip = Clip { way, area, radii };
            self.clips = self.clips.iter().copied().chain([clip]).collect();
        }
    }

    pub(super) fn is_hidden(&self) -> bool {
        is_empty(overlap(self.clip, self.room))
    }

    pub(super) fn shape(&self, patch: Patch) -> Item {
        let is_soft = !self.is_hard && !self.way().is_upright();
        Item::Shape(Shape {
            area: Some(patch.area),
            way: self.way(),
            color: patch.color,
            paint: patch.paint,
            mask: patch.mask,
            is_smooth: [is_soft; 4],
            is_nearest: patch.is_nearest.unwrap_or(self.is_nearest),
            clip: self.clip,
            clips: self.clips.clone(),
            blend: Blend::Over,
        })
    }
}

pub(super) fn gathered(items: Vec<Item>, room: [f32; 4]) -> Option<(Arc<Picture>, [f32; 4])> {
    let shapes: Vec<Shape> = items.into_iter().map(Item::into_shape).collect();
    let bounds = shapes.iter().filter_map(Shape::bounds).reduce(around)?;
    let seen = overlap(bounds, room);
    let area = [
        seen[0].floor(),
        seen[1].floor(),
        seen[2].ceil(),
        seen[3].ceil(),
    ];
    if is_empty(area) {
        return None;
    }
    let extent = [area[2] - area[0], area[3] - area[1]].map(|len| len as u32);
    Some((Picture::part(extent, shapes, [area[0], area[1]]), area))
}

pub(super) fn painted(patches: Vec<Patch>, area: [f32; 4], density: f32) -> Arc<Picture> {
    let (extent, scale) = texels(area, density);
    let space = Space::offset([-area[0], -area[1], 0.0])
        .then(&Space::scaled([scale[0], scale[1], 1.0], [0.0; 3]));
    let size = [area[2] - area[0], area[3] - area[1]];
    let room = [0.0, 0.0, extent[0] as f32, extent[1] as f32];
    let around = Surroundings::of_target(space, size, room);
    let shapes = patches
        .into_iter()
        .map(|patch| around.shape(patch).into_shape())
        .collect();
    Picture::part(extent, shapes, [0.0; 2])
}

pub(super) fn texels(area: [f32; 4], density: f32) -> ([u32; 2], [f32; 2]) {
    let size = [area[2] - area[0], area[3] - area[1]].map(|len| len.max(f32::MIN_POSITIVE));
    let most = Picture::MOST_LEN as f32;
    let extent = size.map(|len| (len * density).ceil().clamp(1.0, most) as u32);
    let scale = [0, 1].map(|axis| extent[axis] as f32 / size[axis]);
    (extent, scale)
}
