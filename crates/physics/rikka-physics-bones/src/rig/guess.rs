use std::collections::BTreeMap;

use glam::{Mat4, Vec3};
use rikka_humanoid::Anatomy;
use rikka_model_core::{
    ColliderShape, HumanBone, Model, NodeId, Profile, Strand, Swing, SwingCollider, SwingKind,
    Swings,
};

use rikka_spatial::closest_point_on_segment;

use super::skin::{RestVertex, rest_vertices};

const SHORTEST_SEGMENT: f32 = 0.005;
const TIP_LENGTH: f32 = 0.05;
const LONG_HAIR: f32 = 0.2;
const THICKNESS: f32 = 0.2;
const RADII: (f32, f32) = (0.004, 0.025);
const BODY_RADII: (f32, f32) = (0.015, 0.25);
const BODY_QUANTILE: f32 = 0.4;
const FARTHEST_SKIN: f32 = 0.4;

const SEGMENTS: [(HumanBone, &[HumanBone]); 15] = [
    (HumanBone::Hips, &[HumanBone::Spine]),
    (
        HumanBone::Spine,
        &[HumanBone::Chest, HumanBone::UpperChest, HumanBone::Neck],
    ),
    (HumanBone::Chest, &[HumanBone::UpperChest, HumanBone::Neck]),
    (HumanBone::UpperChest, &[HumanBone::Neck]),
    (HumanBone::Neck, &[HumanBone::Head]),
    (HumanBone::LeftUpperArm, &[HumanBone::LeftLowerArm]),
    (HumanBone::LeftLowerArm, &[HumanBone::LeftHand]),
    (HumanBone::RightUpperArm, &[HumanBone::RightLowerArm]),
    (HumanBone::RightLowerArm, &[HumanBone::RightHand]),
    (HumanBone::LeftUpperLeg, &[HumanBone::LeftLowerLeg]),
    (HumanBone::LeftLowerLeg, &[HumanBone::LeftFoot]),
    (HumanBone::RightUpperLeg, &[HumanBone::RightLowerLeg]),
    (HumanBone::RightLowerLeg, &[HumanBone::RightFoot]),
    (HumanBone::LeftFoot, &[HumanBone::LeftToes]),
    (HumanBone::RightFoot, &[HumanBone::RightToes]),
];

type Alike = (SwingKind, Vec<Strand>, f32);

/// Swings for the bones that look as if they should swing, with the body to bounce off. For
/// models that do not say how they swing.
#[must_use]
pub fn guess_swings(model: &Model, anatomy: &Anatomy) -> Swings {
    if anatomy.swings().is_empty() {
        return Swings::default();
    }
    let rest = model.world_transforms();
    let colliders = body_colliders(model, anatomy);
    let mut alike: BTreeMap<(Option<NodeId>, usize), Alike> = BTreeMap::new();
    for swing in anatomy.swings() {
        for nodes in strands(model, swing.nodes()) {
            let tail = tail(model, &rest, &nodes);
            let length = length(&rest, &nodes, tail);
            let kind = match (swing.is_flesh(), swing.bone()) {
                (true, _) => SwingKind::Flesh,
                (false, Some(HumanBone::Head)) if length < LONG_HAIR => SwingKind::ShortHair,
                (false, Some(HumanBone::Head)) => SwingKind::LongHair,
                (false, _) => SwingKind::Ribbon,
            };
            let radius = length / nodes.len() as f32 * THICKNESS;
            let (_, strands, radii) = alike
                .entry((swing.anchor(), kind as usize))
                .or_insert_with(|| (kind, Vec::new(), 0.0));
            strands.push(Strand {
                nodes,
                tail: Some(tail),
            });
            *radii += radius;
        }
    }
    let swings = alike
        .into_values()
        .map(|(kind, strands, radii)| Swing {
            name: strands
                .first()
                .and_then(|strand| strand.nodes.first())
                .map(|node| model.node(*node).name.clone())
                .unwrap_or_default(),
            radius: Profile::from((radii / strands.len() as f32).clamp(RADII.0, RADII.1)),
            strands,
            feel: kind.feel(),
            limit: kind.limit(),
            colliders: match kind {
                SwingKind::Flesh => Vec::new(),
                _ => (0..colliders.len()).collect(),
            },
            ..Swing::default()
        })
        .collect();
    Swings { swings, colliders }
}

fn strands(model: &Model, members: &[NodeId]) -> Vec<Vec<NodeId>> {
    let below = |node: NodeId| {
        let children = model.node(node).children.iter().copied();
        children.filter(|child| members.contains(child))
    };
    let mut waiting: Vec<NodeId> = members
        .iter()
        .copied()
        .filter(|node| {
            let parent = model.node(*node).parent;
            parent.is_none_or(|parent| !members.contains(&parent))
        })
        .collect();
    let mut strands = Vec::new();
    while let Some(root) = waiting.pop() {
        let mut strand = vec![root];
        let mut at = root;
        loop {
            let mut children = below(at);
            let Some(next) = children.next() else {
                break;
            };
            waiting.extend(children);
            strand.push(next);
            at = next;
        }
        strands.push(strand);
    }
    strands
}

fn position(rest: &[Mat4], node: NodeId) -> Vec3 {
    rest.get(node.index())
        .map_or(Vec3::ZERO, |world| world.w_axis.truncate())
}

fn tail(model: &Model, rest: &[Mat4], nodes: &[NodeId]) -> Vec3 {
    let last = nodes[nodes.len() - 1];
    let head = position(rest, last);
    let children = &model.node(last).children;
    let tip = children
        .iter()
        .map(|child| position(rest, *child))
        .find(|tip| tip.distance(head) >= SHORTEST_SEGMENT)
        .unwrap_or_else(|| {
            let parent = model.node(last).parent;
            let from = parent.map_or(head + Vec3::Y, |parent| position(rest, parent));
            head + (head - from).normalize_or(Vec3::NEG_Y) * TIP_LENGTH
        });
    rest.get(last.index())
        .map_or(Vec3::ZERO, |world| world.inverse().transform_point3(tip))
}

fn length(rest: &[Mat4], nodes: &[NodeId], tail: Vec3) -> f32 {
    let along = nodes
        .windows(2)
        .map(|pair| position(rest, pair[0]).distance(position(rest, pair[1])))
        .sum::<f32>();
    let last = nodes[nodes.len() - 1];
    let world = rest.get(last.index()).copied().unwrap_or(Mat4::IDENTITY);
    along + world.transform_vector3(tail).length()
}

/// Balls and capsules that fill the limbs, the torso and the head of a figure.
#[must_use]
pub fn body_colliders(model: &Model, anatomy: &Anatomy) -> Vec<SwingCollider> {
    let rest = model.world_transforms();
    let vertices = rest_vertices(model, &rest);
    let skin_of = |bone: HumanBone, node: NodeId| -> Vec<Vec3> {
        let twists: Vec<NodeId> = anatomy
            .twists()
            .filter(|(twisted, _)| *twisted == bone)
            .map(|(_, twist)| twist)
            .collect();
        vertices
            .iter()
            .filter(|vertex: &&RestVertex| vertex.node == node || twists.contains(&vertex.node))
            .map(|vertex| vertex.position)
            .collect()
    };
    let local = |node: NodeId, point: Vec3| {
        rest.get(node.index())
            .map_or(point, |world| world.inverse().transform_point3(point))
    };
    let mut colliders = Vec::new();
    for (bone, next) in SEGMENTS {
        let Some(node) = anatomy.node(bone) else {
            continue;
        };
        let Some(end) = next.iter().find_map(|next| anatomy.node(*next)) else {
            continue;
        };
        let (start, end) = (position(&rest, node), position(&rest, end));
        if start.distance(end) < SHORTEST_SEGMENT {
            continue;
        }
        let distances: Vec<f32> = skin_of(bone, node)
            .into_iter()
            .map(|point| point.distance(closest_point_on_segment(point, start, end).point))
            .filter(|distance| *distance <= FARTHEST_SKIN)
            .collect();
        let Some(radius) = quantile(distances, BODY_QUANTILE) else {
            continue;
        };
        colliders.push(SwingCollider {
            node,
            shape: ColliderShape::Capsule {
                start: local(node, start),
                end: local(node, end),
                radius: radius.clamp(BODY_RADII.0, BODY_RADII.1),
            },
            inside: false,
        });
    }
    if let Some(head) = anatomy.node(HumanBone::Head) {
        let skin = skin_of(HumanBone::Head, head);
        let center = skin.iter().copied().sum::<Vec3>() / skin.len().max(1) as f32;
        let distances = skin.iter().map(|point| point.distance(center)).collect();
        if let Some(radius) = quantile(distances, BODY_QUANTILE) {
            colliders.push(SwingCollider {
                node: head,
                shape: ColliderShape::Sphere {
                    center: local(head, center),
                    radius: radius.clamp(BODY_RADII.0, BODY_RADII.1),
                },
                inside: false,
            });
        }
    }
    colliders
}

fn quantile(mut values: Vec<f32>, at: f32) -> Option<f32> {
    values.sort_by(f32::total_cmp);
    let last = values.len().checked_sub(1)?;
    values.get((last as f32 * at).round() as usize).copied()
}
