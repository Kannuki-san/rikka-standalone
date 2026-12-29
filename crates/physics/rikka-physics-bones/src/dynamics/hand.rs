use glam::{Quat, Vec3};
use rikka_model_core::NodeId;
use rikka_physics_world::{
    Axis, Body, BodyId, D6, Drive, JointId, Motion, Spring, Transform, World,
};

use super::Pull;
use crate::error::Result;

const GRIP: f32 = 12.0;

#[derive(Debug)]
struct Held {
    node: NodeId,
    at: Vec3,
    hand: BodyId,
    joint: JointId,
}

/// A hand that draws a body towards itself.
#[derive(Debug, Default)]
pub(super) struct Hand {
    held: Option<Held>,
}

impl Hand {
    /// Takes hold, follows or lets go. `body_of` gives the body of a bone and where a place in
    /// the bone's space lies on it, with the most force the hand may use.
    pub(super) fn reach(
        &mut self,
        world: &mut World,
        pull: Option<&Pull>,
        body_of: impl Fn(NodeId, Vec3) -> Option<(BodyId, Vec3, f32)>,
    ) -> Result<()> {
        let is_same =
            |held: &Held| pull.is_some_and(|pull| pull.node == held.node && pull.at == held.at);
        if let Some(held) = self.held.take_if(|held| !is_same(held)) {
            world.destroy_joint(held.joint)?;
            world.destroy_body(held.hand)?;
        }
        let Some(pull) = pull else {
            return Ok(());
        };
        let to = Transform::new(pull.to, Quat::IDENTITY);
        if let Some(held) = &self.held {
            return Ok(world.move_to(held.hand, to)?);
        }
        let Some((body, place, strength)) = body_of(pull.node, pull.at) else {
            return Ok(());
        };
        let hand = world.create_body(Body::kinematic().pose(to).sleep(false))?;
        let grip = Drive::spring(Spring::hertz(GRIP).damping_ratio(1.0)).max_effort(strength);
        let joint = [Axis::LinearX, Axis::LinearY, Axis::LinearZ]
            .into_iter()
            .fold(
                D6::new(hand, body)
                    .local_frames(Transform::IDENTITY, Transform::new(place, Quat::IDENTITY))
                    .linear(Motion::Free)
                    .angular(Motion::Free),
                |joint, axis| joint.drive(axis, grip),
            );
        self.held = Some(Held {
            node: pull.node,
            at: pull.at,
            hand,
            joint: world.create_joint(joint)?,
        });
        Ok(())
    }
}
