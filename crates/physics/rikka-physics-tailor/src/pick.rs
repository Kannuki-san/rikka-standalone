use glam::Vec3;

use crate::asset::{ClothAsset, Particle};

const MIN_WEIGHT: f32 = 0.02;
const LAYER_TIE: f32 = 0.003;

#[derive(Clone, Debug, PartialEq)]
pub struct ParticlePick {
    pub piece: usize,
    pub centre: usize,
    pub members: Vec<PickWeight>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickWeight {
    pub particle: usize,
    pub weight: f32,
}

impl ClothAsset {
    /// The cloth around a place at rest, without what is sewn on.
    #[must_use]
    pub fn pick(&self, at: Vec3, radius: f32) -> Option<ParticlePick> {
        self.pick_from(at, radius, |particle| !particle.pinned)
    }

    /// Like [`ClothAsset::pick`], with what is sewn on, for pieces whose seams let go.
    #[must_use]
    pub fn pick_loosened(&self, at: Vec3, radius: f32) -> Option<ParticlePick> {
        self.pick_from(at, radius, |_| true)
    }

    /// The cloth of one garment around a place at rest, with what is sewn on.
    #[must_use]
    pub fn pick_garment(&self, garment: u32, at: Vec3, radius: f32) -> Option<ParticlePick> {
        self.pick_from(at, radius, |particle| particle.garment == Some(garment))
    }

    fn pick_from(
        &self,
        at: Vec3,
        radius: f32,
        counts: impl Fn(&Particle) -> bool,
    ) -> Option<ParticlePick> {
        let counts = &counts;
        if radius.is_nan() || radius <= 0.0 || !at.is_finite() {
            return None;
        }
        let (piece, centre, distance) = self
            .pieces
            .iter()
            .enumerate()
            .flat_map(|(index, piece)| {
                piece
                    .particles
                    .iter()
                    .enumerate()
                    .filter(|(_, particle)| counts(particle))
                    .map(move |(particle, data)| (index, particle, data.rest.distance(at)))
            })
            .min_by(|one, two| {
                let layered = |(piece, _, distance): &(usize, usize, f32)| {
                    distance - LAYER_TIE * f32::from(self.pieces[*piece].layer)
                };
                layered(one).total_cmp(&layered(two))
            })?;
        if distance > radius {
            return None;
        }
        let piece_data = &self.pieces[piece];
        let middle = piece_data.particles[centre].rest;
        let members = piece_data
            .particles
            .iter()
            .enumerate()
            .filter(|(_, particle)| counts(particle))
            .filter_map(|(particle, data)| {
                let weight = if particle == centre {
                    1.0
                } else {
                    falloff(data.rest.distance(middle) / radius)
                };
                (weight >= MIN_WEIGHT).then_some(PickWeight { particle, weight })
            })
            .collect();
        Some(ParticlePick {
            piece,
            centre,
            members,
        })
    }
}

fn falloff(share: f32) -> f32 {
    let inside = (1.0 - share * share).max(0.0);
    inside * inside
}
