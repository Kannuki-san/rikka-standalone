use std::f32::consts::{PI, TAU};
use std::time::Duration;

use ade_model_view::Shot;
use glam::{Quat, Vec3};
use rikka_model::Bounds;
use rikka_renderer_3d::Camera;
use rikka_ui::Channel;
use rikka_ui::motion::RESHAPE;

const FIELD_OF_VIEW: f32 = 0.6;
const YAW: f32 = 0.6;
const PITCH: f32 = 0.2;
const MARGIN: f32 = 1.15;
const NEAREST: f32 = 0.05;
const FARTHEST: f32 = 40.0;
const PITCH_LIMIT: f32 = std::f32::consts::FRAC_PI_2 - 1e-3;
const TURN_PER_PIXEL: f32 = 0.008;
const DOLLY_PER_NOTCH: f32 = 1.15;
const CLOSEST_SHARE: f32 = 0.3;

const TARGET_X: usize = 0;
const YAW_AT: usize = 3;
const PITCH_AT: usize = 4;
const DISTANCE_AT: usize = 5;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Aim {
    target: Vec3,
    yaw: f32,
    pitch: f32,
    distance: f32,
}

impl Aim {
    fn values(self) -> [f32; 6] {
        let Vec3 { x, y, z } = self.target;
        [x, y, z, self.yaw, self.pitch, self.distance]
    }

    fn facing(self) -> Vec3 {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch) * Vec3::Z
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Glide {
    channels: [Channel; 6],
    aim: Aim,
    radius: f32,
}

impl Default for Glide {
    fn default() -> Glide {
        let radius = 1.0;
        let aim = Aim {
            target: Vec3::Y * 0.8,
            yaw: YAW,
            pitch: PITCH,
            distance: away(radius),
        };
        Glide {
            channels: aim.values().map(Channel::new),
            aim,
            radius,
        }
    }
}

fn away(radius: f32) -> f32 {
    radius / (FIELD_OF_VIEW * 0.5).sin() * MARGIN
}

impl Glide {
    pub(crate) fn measure(&mut self, bounds: Bounds) {
        self.radius = bounds.radius().max(1e-3);
    }

    pub(crate) fn snap(&mut self) {
        self.channels = self.aim.values().map(Channel::new);
    }

    pub(crate) fn whole(&mut self, bounds: Bounds) {
        self.aim.target = bounds.center();
        self.aim.distance = away(bounds.radius().max(1e-3));
    }

    pub(crate) fn turn_to(&mut self, bounds: Bounds) {
        self.aim.target = bounds.center();
        self.aim.distance = away(bounds.radius().max(self.radius * CLOSEST_SHARE));
    }

    pub(crate) fn stand_like(&mut self, shot: &Shot) {
        let facing = shot.turn * Vec3::Z;
        let yaw = match facing.x.hypot(facing.z) > 1e-3 {
            true => facing.x.atan2(facing.z),
            false => 0.0,
        };
        let from = self.channels[YAW_AT].value;
        self.aim = Aim {
            target: shot.center,
            yaw: from + (yaw - from + PI).rem_euclid(TAU) - PI,
            pitch: facing.y.asin().clamp(-PITCH_LIMIT, PITCH_LIMIT),
            distance: shot.height * 0.5 / (FIELD_OF_VIEW * 0.5).tan() + self.radius * 0.5,
        };
    }

    pub(crate) fn advance(&mut self, elapsed: Duration) -> bool {
        for (channel, target) in self.channels.iter_mut().zip(self.aim.values()) {
            channel.advance(RESHAPE, target, elapsed);
        }
        let mut channels = self.channels.iter().zip(self.aim.values());
        channels.any(|(channel, target)| !channel.is_resting() || channel.value != target)
    }

    fn drawn(&self) -> Aim {
        let at = |index: usize| self.channels[index].value;
        Aim {
            target: Vec3::from_array(std::array::from_fn(|axis| at(TARGET_X + axis))),
            yaw: at(YAW_AT),
            pitch: at(PITCH_AT),
            distance: at(DISTANCE_AT).max(self.radius * NEAREST),
        }
    }

    pub(crate) fn turn(&mut self, x: f32, y: f32) {
        self.aim = self.drawn();
        self.aim.yaw -= x * TURN_PER_PIXEL;
        self.aim.pitch = (self.aim.pitch + y * TURN_PER_PIXEL).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        self.snap();
    }

    pub(crate) fn pan(&mut self, x: f32, y: f32, height: f32) {
        self.aim = self.drawn();
        let across = 2.0 * self.aim.distance * (FIELD_OF_VIEW * 0.5).tan() / height.max(1.0);
        let facing = self.aim.facing();
        let right = Vec3::Y.cross(facing).normalize_or(Vec3::X);
        self.aim.target += (right * -x + facing.cross(right) * y) * across;
        self.snap();
    }

    pub(crate) fn dolly(&mut self, notches: f32) {
        self.aim = self.drawn();
        self.aim.distance = (self.aim.distance * DOLLY_PER_NOTCH.powf(-notches))
            .clamp(self.radius * NEAREST, self.radius * FARTHEST);
        self.snap();
    }

    pub(crate) fn camera(&self, aspect: f32) -> Camera {
        let aim = self.drawn();
        Camera::look_at(
            aim.target + aim.facing() * aim.distance,
            aim.target,
            Vec3::Y,
            FIELD_OF_VIEW,
            aspect,
            self.radius * 0.01,
        )
    }

    pub(crate) fn distance(&self) -> f32 {
        self.drawn().distance
    }
}
