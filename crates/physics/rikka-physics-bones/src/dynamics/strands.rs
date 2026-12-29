use std::f32::consts::{FRAC_PI_2, FRAC_PI_6, TAU};

use glam::{Mat4, Quat, Vec3};
use rikka_model_core::{ColliderShape, Instance, NodeId, Pose};
use rikka_physics_world::{
    Axis, Body, BodyId, Capsule, Cuboid, D6, Distance, Drive, Filter, JointId, Material, Motion,
    Plane, Shape, ShapeDef, Sphere, Spring, Transform, World,
};

use rikka_physics_tailor::{Airflow, Wind};

use super::Environment;
use super::air::air_at;
use super::hand::Hand;
use super::rigid::{matrix_of, transform_of, turn_rate};
use crate::error::Result;
use crate::rig::{Holder, Reach, StrandCollider, StrandPart, StrandRig, StrandShape};

const SUBTICKS: u32 = 2;
const SUBSTEPS: u32 = 4;
const FRICTION: f32 = 0.3;
const JOINT_HERTZ: f32 = 120.0;
const JOINT_DAMPING: f32 = 2.0;
const LEAP: f32 = 0.5;
const LEAP_TURN: f32 = 1.0;
const ARRIVAL: u32 = 12;
const GRASP: f32 = 150.0;
const STRETCH_PACE: f32 = 3.0;
const WEAVE_PACE: f32 = 2.0;
const WEAVE_GIVES: f32 = 1.05;
const WEAVE_FOLDS: f32 = 0.3;
const PLANE_REACH: f32 = 4.0;
const WALL: f32 = 0.1;
const STILL_TARGET: f32 = 1.0e-6;

#[derive(Debug)]
struct Part {
    id: BodyId,
    joint: JointId,
    frames: (Quat, Quat),
    target: Quat,
    next: Transform,
    held: bool,
    /// How fast the anchor's movement would carry the bone, as of the last tick.
    ridden: (Vec3, Vec3),
}

#[derive(Debug)]
struct Follower {
    id: BodyId,
    node: Option<NodeId>,
    part: Option<usize>,
    last: Transform,
    next: Transform,
}

#[derive(Debug)]
pub(super) struct StrandDynamics {
    world: World,
    parts: Vec<Part>,
    anchors: Vec<Follower>,
    colliders: Vec<Follower>,
    hand: Hand,
    weights: Vec<(f32, Vec3)>,
    drives: Vec<(NodeId, Mat4)>,
    gravity: Vec3,
    motion: f32,
}

impl StrandDynamics {
    pub(super) fn new(rig: &StrandRig, rate: f32) -> Result<StrandDynamics> {
        let mut world = World::builder()
            .gravity(Vec3::ZERO)
            .tick_rate(rate.round() as u32 * SUBTICKS)
            .substeps(SUBSTEPS)
            .workers(1usize)
            .build()?;
        let surface = Material::default().friction(FRICTION).restitution(0.0);
        let still = Filter::default().mask(StrandRig::SWINGS);
        world.create_body(
            Body::fixed().shape(
                ShapeDef::new(Plane::up())
                    .filter(still.category(StrandRig::FLOOR))
                    .material(surface),
            ),
        )?;
        let mut anchors = Vec::with_capacity(rig.anchors.len());
        for anchor in &rig.anchors {
            anchors.push(Follower {
                id: world.create_body(Body::kinematic().sleep(false))?,
                node: anchor.node,
                part: None,
                last: Transform::IDENTITY,
                next: Transform::IDENTITY,
            });
        }
        let mut colliders = Vec::with_capacity(rig.colliders.len());
        for collider in &rig.colliders {
            let id = world.create_body(Body::kinematic().sleep(false))?;
            for shape in collider_shapes(collider) {
                let shape = ShapeDef::new(shape)
                    .filter(still.category(collider.category))
                    .material(surface);
                world.create_shape(id, shape)?;
            }
            colliders.push(Follower {
                id,
                node: Some(collider.node),
                part: rig.parts.iter().position(|part| part.node == collider.node),
                last: Transform::IDENTITY,
                next: Transform::IDENTITY,
            });
        }
        let mut parts: Vec<Part> = Vec::with_capacity(rig.parts.len());
        for part in &rig.parts {
            let rest = Transform::new(part.rest.0, part.rest.1);
            let own = Filter::default()
                .category(StrandRig::SWINGS)
                .group(part.group);
            let shape = ShapeDef::new(part_shape(part))
                .filter(own.mask(part.mask))
                .material(surface);
            let mut body = Body::dynamic()
                .pose(rest)
                .mass(part.mass)
                .gravity_scale(part.gravity)
                .sleep(false)
                .shape(shape);
            if let Some(tip) = part.tip {
                let ball = ShapeDef::new(Sphere::with_center(part.end, tip.radius))
                    .filter(own.mask(tip.mask))
                    .material(surface)
                    .density(0.0);
                body = body.shape(ball);
            }
            let id = world.create_body(body)?;
            let (holder, above) = match part.holder {
                Holder::Part(index) => (parts[index].id, rig.parts[index].rest),
                Holder::Anchor(index) => (anchors[index].id, rig.anchors[index].rest),
            };
            let held = match part.holder {
                Holder::Part(index) => Some(&rig.parts[index]),
                Holder::Anchor(_) => None,
            };
            let above = Transform::new(above.0, above.1);
            let joint = join(&mut world, (holder, above), held, id, part)?;
            parts.push(joint);
        }
        for link in &rig.links {
            let (one, other) = link.parts;
            let end = |index: usize| Transform::new(rig.parts[index].end, Quat::IDENTITY);
            world.create_joint(
                Distance::new(parts[one].id, parts[other].id)
                    .local_frames(end(one), end(other))
                    .collide_connected(false)
                    .length(link.length)
                    .range(link.length * WEAVE_FOLDS..=link.length * WEAVE_GIVES)
                    .spring(Spring::hertz(link.hertz * WEAVE_PACE).damping_ratio(1.0)),
            )?;
        }
        Ok(StrandDynamics {
            weights: vec![(0.0, Vec3::ZERO); parts.len()],
            drives: Vec::with_capacity(parts.len()),
            world,
            parts,
            anchors,
            colliders,
            hand: Hand::default(),
            gravity: Vec3::ZERO,
            motion: 0.0,
        })
    }

    pub(super) fn motion(&self) -> f32 {
        self.motion
    }

    /// Begins in the pose the instance has, where bones that another run has too swing on as they do
    /// there.
    pub(super) fn carry_on(
        &mut self,
        rig: &StrandRig,
        instance: &mut Instance,
        before: &StrandDynamics,
        rig_before: &StrandRig,
    ) -> Result<()> {
        self.seat(rig, instance)?;
        for (part, held) in self.parts.iter_mut().zip(&rig.parts) {
            let known = rig_before
                .parts
                .iter()
                .position(|old| old.node == held.node);
            if let Some(old) = known.map(|index| &before.parts[index]) {
                self.world
                    .set_pose(part.id, before.world.latest_pose(old.id)?)?;
                self.world
                    .set_linear_velocity(part.id, before.world.linear_velocity(old.id)?)?;
                self.world
                    .set_angular_velocity(part.id, before.world.angular_velocity(old.id)?)?;
                part.ridden = old.ridden;
            }
        }
        self.place_colliders(true)?;
        self.write(rig, instance)
    }

    /// Brings the figure from its rest into the pose it has, so that limbs push aside what they
    /// would otherwise start within or behind.
    pub(super) fn reset(&mut self, rig: &StrandRig, instance: &mut Instance) -> Result<()> {
        instance.clear_driven();
        if self.colliders.is_empty() {
            instance.refresh();
            return self.seat(rig, instance);
        }
        let (posed, place) = (instance.pose().clone(), instance.transform());
        let rest = Pose::rest(instance.model());
        let trunk = self.trunk(rig);
        let stands = |instance: &Instance| match trunk {
            Some(trunk) => instance.animated_worlds()[trunk.index()],
            None => Mat4::IDENTITY,
        };
        let stood = place * stands(instance);
        let calm = Environment {
            gravity: Vec3::ZERO,
            wind: Wind::CALM,
            clock: 0.0,
            held: &[],
            pull: None,
        };
        for tick in 0..=ARRIVAL {
            let mut between = posed.clone();
            between.blend(&rest, 1.0 - tick as f32 / ARRIVAL as f32);
            *instance.pose_mut() = between;
            instance.refresh();
            instance.set_transform(stood * stands(instance).inverse());
            match tick {
                0 => self.seat(rig, instance)?,
                _ => self.step(rig, instance, &calm)?,
            }
        }
        *instance.pose_mut() = posed;
        instance.set_transform(place);
        self.calm()
    }

    /// The bone that holds most of what swings.
    fn trunk(&self, rig: &StrandRig) -> Option<NodeId> {
        let held = |anchor: usize| {
            rig.parts
                .iter()
                .filter(|part| part.anchor == anchor)
                .count()
        };
        (0..rig.anchors.len())
            .max_by_key(|anchor| held(*anchor))
            .and_then(|anchor| self.anchors[anchor].node)
    }

    /// Puts everything where the pose has it.
    fn seat(&mut self, rig: &StrandRig, instance: &Instance) -> Result<()> {
        self.aim(rig, instance, &[])?;
        for part in &mut self.parts {
            self.world.set_pose(part.id, part.next)?;
        }
        for anchor in &mut self.anchors {
            anchor.last = anchor.next;
            self.world.set_pose(anchor.id, anchor.next)?;
        }
        self.place_colliders(true)?;
        self.calm()
    }

    /// Takes all movement away.
    fn calm(&mut self) -> Result<()> {
        for part in &mut self.parts {
            part.ridden = (Vec3::ZERO, Vec3::ZERO);
            self.world.set_linear_velocity(part.id, Vec3::ZERO)?;
            self.world.set_angular_velocity(part.id, Vec3::ZERO)?;
        }
        self.motion = 0.0;
        Ok(())
    }

    /// Puts colliders at once where they belong: all of them, or those that leapt there.
    fn place_colliders(&mut self, all: bool) -> Result<()> {
        for collider in &mut self.colliders {
            if let Some(part) = collider.part {
                collider.next = self.world.latest_pose(self.parts[part].id)?;
            }
            if all || collider.leaps() {
                collider.last = collider.next;
                self.world.set_pose(collider.id, collider.next)?;
            }
        }
        Ok(())
    }

    pub(super) fn step(
        &mut self,
        rig: &StrandRig,
        instance: &mut Instance,
        environment: &Environment<'_>,
    ) -> Result<()> {
        if environment.gravity != self.gravity {
            self.world.set_gravity(environment.gravity)?;
            self.gravity = environment.gravity;
        }
        self.aim(rig, instance, environment.held)?;
        self.leap(rig)?;
        self.weigh(rig);
        let parts = &self.parts;
        self.hand
            .reach(&mut self.world, environment.pull.as_ref(), |node, at| {
                let index = rig.parts.iter().position(|part| part.node == node)?;
                let grasp = rig.parts[index].hanging_mass * GRASP;
                Some((parts[index].id, at, grasp))
            })?;
        let airflow = environment.wind.airflow_at(environment.clock);
        let subtick = f64::from(self.world.tick_rate()).recip();
        for tick in 1..=SUBTICKS {
            self.follow(
                rig,
                (tick - 1) as f32 / SUBTICKS as f32,
                tick as f32 / SUBTICKS as f32,
            )?;
            self.hold_up(rig)?;
            self.blow(rig, &airflow, environment.clock)?;
            self.world.advance(subtick);
        }
        for follower in self.anchors.iter_mut().chain(&mut self.colliders) {
            follower.last = follower.next;
        }
        self.write(rig, instance)
    }

    /// Reads where the animation wants everything to be.
    fn aim(&mut self, rig: &StrandRig, instance: &Instance, held: &[NodeId]) -> Result<()> {
        let place = transform_of(instance.transform());
        let animated = instance.animated_worlds();
        let posed = |node: Option<NodeId>| match node.and_then(|node| animated.get(node.index())) {
            Some(world) => place.mul(&transform_of(*world)),
            None => place,
        };
        for anchor in &mut self.anchors {
            anchor.next = posed(anchor.node);
        }
        for collider in &mut self.colliders {
            if collider.part.is_none() {
                collider.next = posed(collider.node);
            }
        }
        for (part, shape) in self.parts.iter_mut().zip(&rig.parts) {
            part.next = posed(Some(shape.node));
            part.held = held.contains(&shape.node);
        }
        for (index, shape) in rig.parts.iter().enumerate() {
            let holder = match shape.holder {
                Holder::Part(holder) => self.parts[holder].next.q,
                Holder::Anchor(anchor) => self.anchors[anchor].next.q,
            };
            let part = &mut self.parts[index];
            let seen = (holder * part.frames.0).inverse() * (part.next.q * part.frames.1);
            let target = seen.normalize();
            if 1.0 - target.dot(part.target).abs() > STILL_TARGET {
                part.target = target;
                self.world
                    .set_joint_target(part.joint, Transform::new(Vec3::ZERO, target))?;
            }
        }
        Ok(())
    }

    /// Sums up what hangs from every joint in the posed shape, tips first.
    fn weigh(&mut self, rig: &StrandRig) {
        self.weights.fill((0.0, Vec3::ZERO));
        for (index, shape) in rig.parts.iter().enumerate().rev() {
            let next = &self.parts[index].next;
            let own = shape.mass * shape.gravity;
            let middle = next.p + next.q * (shape.end * 0.5);
            self.weights[index].0 += own;
            self.weights[index].1 += middle * own;
            if let Holder::Part(holder) = shape.holder {
                let (weight, moment) = self.weights[index];
                self.weights[holder].0 += weight;
                self.weights[holder].1 += moment;
            }
        }
    }

    /// Takes everything along at once when the figure is put somewhere else or turned around.
    fn leap(&mut self, rig: &StrandRig) -> Result<()> {
        let is_elsewhere = self.anchors.iter().any(Follower::leaps);
        for (index, anchor) in self.anchors.iter_mut().enumerate() {
            if !anchor.leaps() {
                continue;
            }
            let travel = anchor.next.mul(&anchor.last.inverse());
            anchor.last = anchor.next;
            self.world.set_pose(anchor.id, anchor.next)?;
            for (part, shape) in self.parts.iter_mut().zip(&rig.parts) {
                if shape.anchor != index {
                    continue;
                }
                let pose = self.world.latest_pose(part.id)?;
                let linear = travel.q * self.world.linear_velocity(part.id)?;
                let angular = travel.q * self.world.angular_velocity(part.id)?;
                self.world.set_pose(part.id, travel.mul(&pose))?;
                self.world.set_linear_velocity(part.id, linear)?;
                self.world.set_angular_velocity(part.id, angular)?;
                part.ridden = (travel.q * part.ridden.0, travel.q * part.ridden.1);
            }
        }
        self.place_colliders(is_elsewhere)
    }

    fn follow(&mut self, rig: &StrandRig, from: f32, to: f32) -> Result<()> {
        let rate = self.world.tick_rate() as f32;
        for (part, shape) in self.parts.iter_mut().zip(&rig.parts) {
            let anchor = &self.anchors[shape.anchor];
            let (before, after) = (anchor.along(from), anchor.along(to));
            let spin = turn_rate(before.q, after.q) * rate;
            let middle = self.world.center_of_mass(part.id)?;
            let travel = (after.p - before.p) * rate + spin.cross(middle - before.p);
            let gained = (travel - part.ridden.0, spin - part.ridden.1);
            part.ridden = (travel, spin);
            if part.held {
                let pose = self.world.latest_pose(part.id)?;
                let share = (to - from) / (1.0 - from);
                let turn = pose.q.slerp(part.next.q, share).normalize();
                let arm = pose.q.inverse() * (middle - pose.p);
                let goal = pose.p.lerp(part.next.p, share) + turn * arm;
                self.world
                    .set_linear_velocity(part.id, (goal - middle) * rate)?;
                self.world
                    .set_angular_velocity(part.id, turn_rate(pose.q, turn) * rate)?;
            } else if shape.carried > 0.0 {
                let linear = self.world.linear_velocity(part.id)? + gained.0 * shape.carried;
                let angular = self.world.angular_velocity(part.id)? + gained.1 * shape.carried;
                self.world.set_linear_velocity(part.id, linear)?;
                self.world.set_angular_velocity(part.id, angular)?;
            }
        }
        for follower in self.anchors.iter().chain(&self.colliders) {
            self.world.move_to(follower.id, follower.along(to))?;
        }
        Ok(())
    }

    /// Turns every joint against the weight its modelled shape already holds.
    fn hold_up(&mut self, rig: &StrandRig) -> Result<()> {
        if self.gravity == Vec3::ZERO {
            return Ok(());
        }
        for (index, shape) in rig.parts.iter().enumerate() {
            if shape.support <= 0.0 {
                continue;
            }
            let (weight, moment) = self.weights[index];
            let lever = moment - self.parts[index].next.p * weight;
            let torque = lever.cross(self.gravity) * -shape.support;
            self.world.apply_torque(self.parts[index].id, torque)?;
            if let Holder::Part(holder) = shape.holder {
                self.world.apply_torque(self.parts[holder].id, -torque)?;
            }
        }
        Ok(())
    }

    fn blow(&mut self, rig: &StrandRig, airflow: &Airflow, clock: f64) -> Result<()> {
        let tick = (self.world.tick_rate() as f32).recip();
        for (part, shape) in self.parts.iter().zip(&rig.parts) {
            if shape.air <= 0.0 || part.held {
                continue;
            }
            let pose = self.world.latest_pose(part.id)?;
            let middle = pose.p + pose.q * (shape.end * 0.5);
            let air = air_at(airflow, clock, middle) * shape.wind;
            let slip = air - self.world.linear_velocity(part.id)?;
            let taken = -(-shape.air * tick).exp_m1() / tick;
            self.world
                .apply_force(part.id, slip * (shape.mass * taken), middle)?;
            let inertia = shape.mass * shape.end.length_squared() / 12.0;
            let axis = (pose.q * shape.end).normalize();
            let turning = self.world.angular_velocity(part.id)?;
            let turning = turning.reject_from_normalized(axis);
            self.world
                .apply_torque(part.id, turning * (-inertia * taken))?;
        }
        Ok(())
    }

    fn write(&mut self, rig: &StrandRig, instance: &mut Instance) -> Result<()> {
        let unplace = transform_of(instance.transform()).inverse();
        self.drives.clear();
        self.motion = 0.0;
        for (part, shape) in self.parts.iter().zip(&rig.parts) {
            let speed = self.world.linear_velocity(part.id)?.length();
            self.motion = self.motion.max(speed);
            if !part.held {
                let pose = self.world.latest_pose(part.id)?;
                self.drives
                    .push((shape.node, matrix_of(unplace.mul(&pose))));
            }
        }
        instance.clear_driven();
        for (node, bone) in &self.drives {
            instance.set_driven(*node, Some(*bone));
        }
        Ok(())
    }
}

impl Follower {
    /// Whether it goes farther in one tick than anything alive moves.
    fn leaps(&self) -> bool {
        self.last.p.distance(self.next.p) > LEAP
            || self.last.q.angle_between(self.next.q) > LEAP_TURN
    }

    fn along(&self, share: f32) -> Transform {
        Transform::new(
            self.last.p.lerp(self.next.p, share),
            self.last.q.slerp(self.next.q, share).normalize(),
        )
    }
}

fn join(
    world: &mut World,
    (holder, above): (BodyId, Transform),
    held: Option<&StrandPart>,
    id: BodyId,
    part: &StrandPart,
) -> Result<Part> {
    let rest = Transform::new(part.rest.0, part.rest.1);
    let at = above.inverse_mul(&rest);
    let frames = (at.q * part.limit_turn, part.bone_turn);
    let gives = held.is_some_and(|held| held.stretch > 0.0 || held.squish > 0.0);
    let linear = match gives {
        true => Motion::Free,
        false => Motion::Locked,
    };
    let target = (frames.0.inverse() * at.q * frames.1).normalize();
    let around = |angle: f32| match angle > 0.0 {
        true => Motion::Limited {
            lower: -angle,
            upper: angle,
        },
        false => Motion::Locked,
    };
    let joint = D6::new(holder, id)
        .local_frames(
            Transform::new(at.p, frames.0),
            Transform::new(Vec3::ZERO, frames.1),
        )
        .collide_connected(false)
        .softness(Spring::hertz(JOINT_HERTZ).damping_ratio(JOINT_DAMPING))
        .linear(linear)
        .angular(Motion::Free);
    let joint = match part.reach {
        Reach::Free => joint,
        Reach::Cone(angle) if angle > 0.0 => joint.cone(angle, angle),
        Reach::Cone(_) => joint
            .motion(Axis::SwingX, Motion::Locked)
            .motion(Axis::SwingY, Motion::Locked),
        Reach::Hinge(angle) => joint
            .motion(Axis::SwingX, around(angle))
            .motion(Axis::SwingY, Motion::Locked),
        Reach::Spherical { pitch, yaw } => joint
            .motion(Axis::SwingX, around(pitch))
            .motion(Axis::SwingY, around(yaw)),
    };
    let spring = Drive::spring(Spring::stiffness(part.stiffness).damping(part.damping));
    let joint = [Axis::SwingX, Axis::SwingY, Axis::Twist]
        .into_iter()
        .fold(joint, |joint, axis| joint.drive(axis, spring))
        .target(Transform::new(Vec3::ZERO, target));
    let joint = world.create_joint(joint)?;
    if let Some(held) = held.filter(|_| gives) {
        let rate = TAU * held.hertz * STRETCH_PACE;
        let along = Transform::new(at.p, held.bone_turn);
        let back = Transform::new(Vec3::ZERO, at.q.inverse() * held.bone_turn);
        world.create_joint(
            D6::new(holder, id)
                .local_frames(along, back)
                .collide_connected(false)
                .angular(Motion::Free)
                .motion(
                    Axis::LinearZ,
                    Motion::Limited {
                        lower: -held.squish,
                        upper: held.stretch,
                    },
                )
                .drive(
                    Axis::LinearZ,
                    Drive::spring(
                        Spring::stiffness(part.hanging_mass * rate * rate)
                            .damping(2.0 * part.hanging_mass * rate),
                    ),
                ),
        )?;
    }
    Ok(Part {
        id,
        joint,
        frames,
        target,
        next: rest,
        held: false,
        ridden: (Vec3::ZERO, Vec3::ZERO),
    })
}

fn part_shape(part: &StrandPart) -> Shape {
    match part.shape {
        StrandShape::Capsule { end, radius } => {
            let inset = end.clamp_length_max((end.length() * 0.5).min(radius));
            Capsule::segment(inset, end - inset, radius).into()
        }
        StrandShape::Panel {
            center,
            turn,
            half_extents,
        } => Cuboid::with_transform(Transform::new(center, turn), half_extents).into(),
    }
}

fn collider_shapes(collider: &StrandCollider) -> Vec<Shape> {
    match (collider.shape, collider.inside) {
        (ColliderShape::Sphere { center, radius }, false) => {
            vec![Sphere::with_center(center, radius).into()]
        }
        (ColliderShape::Capsule { start, end, radius }, false) => match start == end {
            true => vec![Sphere::with_center(start, radius).into()],
            false => vec![Capsule::segment(start, end, radius).into()],
        },
        (ColliderShape::Plane { center, normal }, _) => {
            let turn = Quat::from_rotation_arc(Vec3::Y, normal.normalize_or(Vec3::Y));
            let middle = center - turn * Vec3::Y * PLANE_REACH;
            let place = Transform::new(middle, turn);
            vec![Cuboid::with_transform(place, Vec3::splat(PLANE_REACH)).into()]
        }
        (ColliderShape::Sphere { center, radius }, true) => shell(center, center, radius),
        (ColliderShape::Capsule { start, end, radius }, true) => shell(start, end, radius),
    }
}

/// Walls around a ball or a capsule, which keep things in.
fn shell(start: Vec3, end: Vec3, radius: f32) -> Vec<Shape> {
    const ROUND: usize = 12;
    let along = end - start;
    let turn = Quat::from_rotation_arc(Vec3::Y, along.normalize_or(Vec3::Y));
    let middle = (start + end) * 0.5;
    let half = along.length() * 0.5;
    let patch = radius * (FRAC_PI_6 * 0.5).tan() * 1.1;
    let wall = |around: f32, up: f32, reach: f32| {
        let lean = Quat::from_rotation_y(around) * Quat::from_rotation_x(-up);
        let lift = match up {
            up if up > 0.0 => half,
            up if up < 0.0 => -half,
            _ => 0.0,
        };
        let out = lean * Vec3::Z * (radius + WALL);
        let place = Transform::new(middle + turn * (out + Vec3::Y * lift), turn * lean);
        Cuboid::with_transform(place, Vec3::new(patch, reach, WALL)).into()
    };
    let mut walls: Vec<Shape> = vec![wall(0.0, FRAC_PI_2, patch), wall(0.0, -FRAC_PI_2, patch)];
    for step in 0..ROUND {
        let around = TAU * step as f32 / ROUND as f32;
        walls.push(wall(around, 0.0, half + patch));
        for up in [FRAC_PI_6, 2.0 * FRAC_PI_6] {
            walls.push(wall(around, up, patch));
            walls.push(wall(around, -up, patch));
        }
    }
    walls
}
