use glam::{Mat4, Quat, Vec3};
use rikka_model_core::NodeId;

use super::rigid::{PartMotion, PartShape};
use super::springs::ColliderShape as SpringShape;
use super::strands::StrandShape;
use super::{BoneRig, Engine};

/// The form of a [`RigShape`], around the origin of its frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RigForm {
    Sphere {
        radius: f32,
    },
    /// Along y.
    Capsule {
        radius: f32,
        half_height: f32,
    },
    Box {
        half_extents: Vec3,
    },
    /// Everything below y = 0.
    Plane,
}

/// What a rig feels of the figure: a part that swings, or one that swinging parts bounce off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigShape {
    /// The bone it moves with. Without one it stands in the world.
    pub node: Option<NodeId>,
    /// Where it lies in the space of the bone.
    pub frame: Mat4,
    pub form: RigForm,
    pub swings: bool,
}

/// A bone that swings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigBone {
    pub node: NodeId,
    /// Where it ends, in its own space.
    pub end: Vec3,
}

fn capsule(start: Vec3, end: Vec3, radius: f32) -> (Mat4, RigForm) {
    let along = end - start;
    let turn = Quat::from_rotation_arc(Vec3::Y, along.normalize_or(Vec3::Y));
    let frame = Mat4::from_rotation_translation(turn, start.midpoint(end));
    let half_height = along.length() * 0.5;
    (
        frame,
        RigForm::Capsule {
            radius,
            half_height,
        },
    )
}

fn sphere(center: Vec3, radius: f32) -> (Mat4, RigForm) {
    (Mat4::from_translation(center), RigForm::Sphere { radius })
}

fn plane(center: Vec3, normal: Vec3) -> (Mat4, RigForm) {
    let turn = Quat::from_rotation_arc(Vec3::Y, normal.normalize_or(Vec3::Y));
    let frame = Mat4::from_rotation_translation(turn, center);
    (frame, RigForm::Plane)
}

impl BoneRig {
    /// Every shape that takes part, to be drawn over the figure.
    #[must_use]
    pub fn shapes(&self) -> Vec<RigShape> {
        let on = |node: NodeId, (frame, form): (Mat4, RigForm), swings: bool| RigShape {
            node: Some(node),
            frame,
            form,
            swings,
        };
        match self.engine() {
            Engine::Empty => Vec::new(),
            Engine::Rigid(rig) => rig
                .parts
                .iter()
                .map(|part| RigShape {
                    node: part.node,
                    frame: part.offset,
                    form: match part.shape {
                        PartShape::Sphere { radius } => RigForm::Sphere { radius },
                        PartShape::Box { half_extents } => RigForm::Box { half_extents },
                        PartShape::Capsule {
                            radius,
                            half_height,
                        } => RigForm::Capsule {
                            radius,
                            half_height,
                        },
                    },
                    swings: part.motion != PartMotion::Follow,
                })
                .collect(),
            Engine::Springs(rig) => {
                let colliders = rig.colliders.iter().map(|collider| {
                    let placed = match collider.shape {
                        SpringShape::Sphere { offset, radius }
                        | SpringShape::InsideSphere { offset, radius } => sphere(offset, radius),
                        SpringShape::Capsule {
                            offset,
                            tail,
                            radius,
                        }
                        | SpringShape::InsideCapsule {
                            offset,
                            tail,
                            radius,
                        } => capsule(offset, tail, radius),
                        SpringShape::Plane { offset, normal } => plane(offset, normal),
                    };
                    on(collider.node, placed, false)
                });
                let links = rig.chains.iter().flat_map(|chain| &chain.links);
                let tips = links.filter(|link| link.hit_radius > 0.0).map(|link| {
                    let tip = sphere(link.axis * link.length, link.hit_radius);
                    on(link.head, tip, true)
                });
                colliders.chain(tips).collect()
            }
            Engine::Strands(rig) => {
                let colliders = rig.colliders.iter().map(|collider| {
                    use rikka_model_core::ColliderShape;
                    let placed = match collider.shape {
                        ColliderShape::Sphere { center, radius } => sphere(center, radius),
                        ColliderShape::Capsule { start, end, radius } => {
                            capsule(start, end, radius)
                        }
                        ColliderShape::Plane { center, normal } => plane(center, normal),
                    };
                    on(collider.node, placed, false)
                });
                let parts = rig.parts.iter().map(|part| {
                    let placed = match part.shape {
                        StrandShape::Capsule { end, radius } => capsule(Vec3::ZERO, end, radius),
                        StrandShape::Panel {
                            center,
                            turn,
                            half_extents,
                        } => (
                            Mat4::from_rotation_translation(turn, center),
                            RigForm::Box { half_extents },
                        ),
                    };
                    on(part.node, placed, true)
                });
                colliders.chain(parts).collect()
            }
        }
    }

    /// The bones that swing and where each of them ends.
    #[must_use]
    pub fn bones(&self) -> Vec<RigBone> {
        match self.engine() {
            Engine::Empty => Vec::new(),
            Engine::Rigid(rig) => rig
                .parts
                .iter()
                .filter(|part| part.motion != PartMotion::Follow)
                .filter_map(|part| {
                    let middle = part.offset.w_axis.truncate();
                    Some(RigBone {
                        node: part.node?,
                        end: middle * 2.0,
                    })
                })
                .collect(),
            Engine::Springs(rig) => rig
                .chains
                .iter()
                .flat_map(|chain| &chain.links)
                .map(|link| RigBone {
                    node: link.head,
                    end: link.axis * link.length,
                })
                .collect(),
            Engine::Strands(rig) => rig
                .parts
                .iter()
                .map(|part| RigBone {
                    node: part.node,
                    end: part.end,
                })
                .collect(),
        }
    }
}
