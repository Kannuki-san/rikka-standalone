use std::sync::Arc;

use glam::Vec3;
use rikka_model_core::Instance;
use rikka_physics_tailor::{ClothAsset, Grab, Limb, MAX_GRABS, ParticlePick};

use crate::ways::Ways;

const REACH: f32 = 0.06;
const MOST_AHEAD: f32 = 0.03;
const SLACK: f32 = 0.12;
const GROUND: f32 = 0.05;
const WIDE: f32 = 0.1;
const WIDENING: f32 = 0.2;
const WIDE_ENOUGH: f32 = 0.6;
const WIDENS_FOR: f32 = 1.0;
const FLARE: f32 = 0.5;
const STRENGTH: f32 = 0.9;

struct Hand {
    pick: Arc<ParticlePick>,
    at: usize,
    limb: Option<Limb>,
    last: Vec3,
    travelled: f32,
    toward: Vec3,
    is_down: bool,
    widened: f32,
    point: Vec3,
}

#[derive(Clone, Copy, Default)]
struct Widening {
    seconds: f32,
    is_done: bool,
}

pub(crate) struct Hold {
    hands: Vec<Hand>,
    widening: Option<Widening>,
    moved: f32,
    way: Vec3,
    speed: f32,
}

#[derive(Clone, Copy)]
struct Held {
    at: usize,
    limb: Option<Limb>,
    rest: Vec3,
    now: Vec3,
}

fn garment_points(asset: &ClothAsset, garment: u32, positions: &[Vec3]) -> Vec<Held> {
    asset
        .pieces
        .iter()
        .flat_map(|piece| &piece.particles)
        .zip(positions)
        .enumerate()
        .filter(|(_, (particle, _))| particle.garment == Some(garment))
        .map(|(at, (particle, now))| Held {
            at,
            limb: particle
                .anchor
                .strongest()
                .and_then(|joint| asset.limb(joint)),
            rest: particle.rest,
            now: *now,
        })
        .collect()
}

fn spread(points: &[Held], along: Vec3) -> Vec<Held> {
    let last = points
        .iter()
        .min_by(|one, other| one.now.dot(along).total_cmp(&other.now.dot(along)));
    let mut chosen: Vec<Held> = last.copied().into_iter().collect();
    let mut nearest = vec![f32::MAX; points.len()];
    while let Some(newest) = chosen.last().filter(|_| chosen.len() < MAX_GRABS) {
        for (distance, point) in nearest.iter_mut().zip(points) {
            *distance = distance.min(point.rest.distance(newest.rest));
        }
        let farthest = nearest
            .iter()
            .zip(points)
            .max_by(|one, other| one.0.total_cmp(other.0));
        match farthest {
            Some((distance, point)) if *distance > REACH => chosen.push(*point),
            _ => break,
        }
    }
    chosen
}

impl Hold {
    pub(crate) fn on(
        asset: &ClothAsset,
        garment: u32,
        positions: &[Vec3],
        is_open: bool,
        speed: Vec3,
    ) -> Hold {
        let points = garment_points(asset, garment, positions);
        let way = speed.normalize_or(Vec3::NEG_Y);
        let chosen = spread(&points, way);
        let hands = chosen.into_iter().filter_map(|held| {
            Some(Hand {
                pick: Arc::new(asset.pick_garment(garment, held.rest, REACH)?),
                at: held.at,
                limb: held.limb,
                last: held.now,
                travelled: 0.0,
                toward: way,
                is_down: false,
                widened: 0.0,
                point: held.now,
            })
        });
        Hold {
            hands: hands.collect(),
            widening: is_open.then(Widening::default),
            moved: 0.0,
            way,
            speed: speed.length(),
        }
    }

    pub(crate) fn go_on(
        &mut self,
        positions: &[Vec3],
        ways: &Ways,
        instance: &Instance,
        seconds: f32,
    ) {
        let middle = self.widening.and_then(|_| ways.middle(instance));
        let ways = ways.off(instance, self.way);
        for way in &ways {
            let is_on = |hand: &Hand| hand.limb == Some(way.limb());
            let mut worn = self.hands.iter().filter(|hand| is_on(hand));
            if worn.all(|hand| way.is_past(positions[hand.at])) {
                for hand in self.hands.iter_mut().filter(|hand| is_on(hand)) {
                    hand.limb = None;
                }
            }
        }
        let outward = |hand: &Hand, now: Vec3| match hand.limb {
            None | Some(Limb::Torso) => middle.map(|at| (now - at).with_y(0.0).normalize_or_zero()),
            Some(_) => None,
        };
        let mut least = f32::INFINITY;
        for hand in &mut self.hands {
            let now = positions[hand.at];
            let way = ways.iter().find(|way| Some(way.limb()) == hand.limb);
            hand.toward = way.and_then(|way| way.toward(now)).unwrap_or(self.way);
            hand.travelled += (now - hand.last).dot(hand.toward);
            hand.widened += outward(hand, now).map_or(0.0, |out| (now - hand.last).dot(out));
            hand.last = now;
            hand.is_down = self.way.y < 0.0 && now.y < GROUND;
            if !hand.is_down {
                least = least.min(hand.travelled);
            }
        }
        if let Some(widening) = &mut self.widening {
            let widened: f32 = self.hands.iter().map(|hand| hand.widened).sum();
            let is_wide = widened >= WIDE_ENOUGH * WIDE * self.hands.len() as f32;
            widening.seconds += seconds;
            widening.is_done |= is_wide || widening.seconds >= WIDENS_FOR;
        }
        if self.widening.is_none_or(|widening| widening.is_done) {
            self.moved = (self.moved + self.speed * seconds).min(least + SLACK);
        }
        let held = self.widening.map_or(0.0, |widening| widening.seconds);
        let wide = (held * WIDENING).min(WIDE) + self.moved * FLARE;
        for hand in &mut self.hands {
            let left = match hand.is_down {
                true => 0.0,
                false => (self.moved - hand.travelled).clamp(0.0, MOST_AHEAD),
            };
            hand.point = hand.last + hand.toward * left;
            if let Some(out) = outward(hand, hand.last) {
                hand.point += out * (wide - hand.widened).clamp(0.0, MOST_AHEAD);
            }
        }
    }

    pub(crate) fn has_sleeves(&self) -> bool {
        let mut limbs = self.hands.iter().filter_map(|hand| hand.limb);
        limbs.any(|limb| matches!(limb, Limb::LeftArm | Limb::RightArm))
    }

    pub(crate) fn grabs(&self) -> impl Iterator<Item = Grab> + '_ {
        self.hands.iter().enumerate().map(|(id, hand)| Grab {
            id: id as u64,
            pick: Arc::clone(&hand.pick),
            point: hand.point,
            strength: STRENGTH,
        })
    }
}
