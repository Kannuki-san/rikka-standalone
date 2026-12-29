use rikka_psd::{
    BlendMode, ChannelId, Compression, Depth, Document, Group, LayerMask, Node, NodePath, Plane,
    Rect, Samples,
};

use crate::area::Area;
use crate::arrange::identify;
use crate::error::{Error, Result};
use crate::layer::{self, LayerId, located};
use crate::region::{Region, Span};

const HIDDEN: u8 = 0;

/// Puts layers into a new group where the topmost of them was, in the order they are stacked.
pub(crate) fn group(document: &mut Document, layers: &[LayerId], name: &str) -> Result<LayerId> {
    let mut paths = layers
        .iter()
        .map(|id| Ok((*id, located(document, *id)?)))
        .collect::<Result<Vec<(LayerId, NodePath)>>>()?;
    paths.sort_by_key(|(id, _)| std::cmp::Reverse(*id));
    paths.dedup_by_key(|(id, _)| *id);
    let nested = |(_, outer): &(LayerId, NodePath)| {
        let mut others = paths.iter();
        others.any(|(_, inner)| outer != inner && outer.holds(inner))
    };
    if paths.iter().any(nested) {
        return Err(Error::MoveIntoItself);
    }
    let mut paths = paths.into_iter();
    let (top, mut target) = paths.next().ok_or(Error::NothingToGroup)?;
    let taken = document.remove_node(&target);
    let mut children = vec![taken.ok_or(Error::UnknownLayer(top))?];
    for (id, path) in paths {
        children.push(document.remove_node(&path).ok_or(Error::UnknownLayer(id))?);
        target = target.after_removal(&path);
    }
    children.reverse();

    let mut group = Group::new(name).with_children(children);
    identify(document, &mut group.layer);
    document.insert_node(&target, Node::Group(group))?;
    layer::id_at(document, &target)
}

/// Puts a group's layers in its place, unless the group itself changes how they look.
pub(crate) fn ungroup(document: &mut Document, id: LayerId) -> Result<LayerId> {
    let at = located(document, id)?;
    match document.node(&at) {
        Some(Node::Group(group)) if !is_plain(group) => return Err(Error::GroupLooks),
        Some(Node::Group(_)) => {}
        Some(Node::Layer(_)) => return Err(Error::NotGroup),
        None => return Err(Error::UnknownLayer(id)),
    }
    let Some(Node::Group(group)) = document.remove_node(&at) else {
        return Err(Error::NotGroup);
    };
    let count = group.children.len();
    for (offset, child) in group.children.into_iter().enumerate() {
        document.insert_node(&at.sibling(at.index() + offset), child)?;
    }
    let left = document.siblings(&at).map_or(0, <[Node]>::len);
    match left {
        0 => Err(Error::LastLayer),
        _ => {
            let top = (at.index() + count.max(1) - 1).min(left - 1);
            layer::id_at(document, &at.sibling(top))
        }
    }
}

fn is_plain(group: &Group) -> bool {
    let record = &group.layer;
    record.visible()
        && record.opacity == u8::MAX
        && record.mask.is_none()
        && !record.clipping
        && group.blend_mode() == BlendMode::PassThrough
}

/// Lets a layer or group show only within `region`, or everywhere again.
pub(crate) fn mask(document: &mut Document, id: LayerId, region: Option<&Region>) -> Result<()> {
    let canvas = Area::sized(document.width, document.height);
    let depth = document.depth;
    let node = layer::node_mut(document, id).ok_or(Error::UnknownLayer(id))?;
    let record = node.layer_mut();
    if record.mask.is_some_and(|mask| mask.flags.from_other_data()) {
        return Err(Error::VectorMask);
    }
    let Some(region) = region else {
        record.mask = None;
        record
            .channels
            .retain(|channel| channel.id != ChannelId::UserMask);
        return Ok(());
    };
    let region = region.clipped(canvas);
    let area = region.bounds().ok_or(Error::NothingSelected)?;
    let mut coverage = vec![HIDDEN; area.width as usize * area.height as usize];
    for (y, spans) in region.rows() {
        let row = (y - area.top) as usize * area.width as usize;
        for span in spans {
            let (from, to) = (span.start - area.left, span.end - area.left);
            coverage[row + from as usize..row + to as usize].fill(span.coverage);
        }
    }
    let plane = Plane::new(area.width, area.height, samples(coverage, depth))?;
    let bounds = Rect::from_size(area.left as i32, area.top as i32, area.width, area.height);
    record.set_mask(LayerMask::new(bounds, HIDDEN), &plane, Compression::Rle)?;
    Ok(())
}

fn samples(coverage: Vec<u8>, depth: Depth) -> Samples {
    let full = f32::from(Span::FULL);
    match depth {
        Depth::One | Depth::Eight => Samples::U8(coverage),
        Depth::Sixteen => Samples::U16(
            coverage
                .into_iter()
                .map(|value| u16::from(value) * 257)
                .collect(),
        ),
        Depth::ThirtyTwo => Samples::F32(
            coverage
                .into_iter()
                .map(|value| f32::from(value) / full)
                .collect(),
        ),
    }
}

/// The document with nothing shown but one layer or group, as it stands inside its groups.
pub(crate) fn alone(document: &Document, id: LayerId) -> Result<Document> {
    let mut document = document.clone();
    let kept = located(&document, id)?;
    hide_others(&mut document.layers, &kept, &mut Vec::new());
    let node = layer::node_mut(&mut document, id).ok_or(Error::UnknownLayer(id))?;
    let record = node.layer_mut();
    record.set_visible(true);
    record.clipping = false;
    Ok(document)
}

fn hide_others(nodes: &mut [Node], kept: &NodePath, at: &mut Vec<usize>) {
    for (index, node) in nodes.iter_mut().enumerate() {
        at.push(index);
        let here = path(at);
        let is_kept = here == *kept;
        let leads_there = here.holds(kept);
        if !is_kept {
            node.layer_mut().set_visible(leads_there);
        }
        if let Node::Group(group) = node
            && leads_there
            && !is_kept
        {
            hide_others(&mut group.children, kept, at);
        }
        at.pop();
    }
}

fn path(indices: &[usize]) -> NodePath {
    let mut indices = indices.iter().copied();
    let root = NodePath::root(indices.next().unwrap_or_default());
    indices.fold(root, |path, index| path.child(index))
}
