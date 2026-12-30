use std::collections::hash_map::Entry;

use glam::{Mat3, Mat4, Quat, Vec3, Vec4};
use rikka_model_core::{
    Animation as Source, Curve, Interpolation, PropertyTrack, Track, Transform, Weights,
};
use rikka_rk3d::{
    Animation, AnimationChannel, AnimationTarget, Array, ElementRef, Frames, KeyInterpolation,
    KeyMaker,
};
use rustc_hash::FxHashMap;

use super::Reading;

fn interpolation_of(interpolation: Interpolation) -> KeyInterpolation {
    match interpolation {
        Interpolation::Step => KeyInterpolation::Step,
        Interpolation::Linear => KeyInterpolation::Linear,
        Interpolation::CubicSpline => KeyInterpolation::Cubic,
    }
}

fn frames<T: Copy, const N: usize>(
    curve: &Curve<T>,
    value: impl Fn(T) -> [f32; N],
    tangent: impl Fn(T) -> [f32; N],
) -> Frames {
    let is_cubic = curve.interpolation == Interpolation::CubicSpline;
    Frames {
        times: curve.times.clone().into(),
        values: curve
            .values
            .iter()
            .enumerate()
            .flat_map(|(at, &held)| match is_cubic && at % 3 != 1 {
                true => tangent(held),
                false => value(held),
            })
            .collect(),
    }
}

struct Moved {
    target: AnimationTarget,
    interpolation: KeyInterpolation,
    frames: Frames,
}

fn name_of(target: &AnimationTarget) -> String {
    match target {
        AnimationTarget::Translation { bone } => format!("{}-translation", bone.key),
        AnimationTarget::Rotation { bone } => format!("{}-rotation", bone.key),
        AnimationTarget::Scale { bone } => format!("{}-scale", bone.key),
        AnimationTarget::Morph { morph } => format!("{}-morph", morph.key),
        AnimationTarget::Expression { expression } => format!("{expression}-expression"),
        AnimationTarget::Visibility { part } => format!("{}-visibility", part.part),
        AnimationTarget::Number { name } => name.clone(),
    }
}

fn channels(moved: Vec<Moved>) -> Vec<AnimationChannel> {
    let mut places: FxHashMap<AnimationTarget, usize> = FxHashMap::default();
    let mut distinct: Vec<Moved> = Vec::new();
    for moved in moved {
        if !moved.frames.fit(&moved.target, moved.interpolation) {
            continue;
        }
        match places.entry(moved.target.clone()) {
            Entry::Occupied(place) => distinct[*place.get()] = moved,
            Entry::Vacant(place) => {
                place.insert(distinct.len());
                distinct.push(moved);
            }
        }
    }
    let mut keys = KeyMaker::new();
    distinct
        .into_iter()
        .map(|moved| AnimationChannel {
            key: keys.make(&name_of(&moved.target), "channel"),
            target: moved.target,
            interpolation: moved.interpolation,
            frames: moved.frames,
        })
        .collect()
}

impl Reading<'_> {
    pub(super) fn read_animations(&mut self) {
        let mut keys = KeyMaker::new();
        for (index, source) in self.model.animations.iter().enumerate() {
            let mut moved = self.moved(source);
            if let Some(id) = self.model.animation_id(index) {
                for channel in self.model.property_channels_of(id) {
                    moved.extend(self.property(channel.target, &channel.track));
                }
            }
            let animation = Animation {
                name: source.name.clone(),
                looping: false,
                channels: channels(moved),
            };
            if !animation.channels.is_empty() {
                let key = keys.make(&source.name, &format!("animation-{}", index + 1));
                self.document.animations.insert(key, animation);
            }
        }
    }

    fn moved(&self, source: &Source) -> Vec<Moved> {
        let mut all = Vec::new();
        for channel in &source.channels {
            if let Track::Weights(weights) = &channel.track {
                all.extend(self.weights(channel.target, weights));
                continue;
            }
            let Some(at) = self.bones.index(channel.target) else {
                continue;
            };
            let bone = self.bones.place(at);
            let (above, own) = self.bones.frames(at);
            all.push(moved(&channel.track, bone, above, own));
        }
        all
    }

    fn weights(&self, node: rikka_model_core::NodeId, weights: &Weights) -> Vec<Moved> {
        let times = Array::from(weights.times.clone());
        (0..weights.count)
            .flat_map(|target| {
                let values: Vec<f32> = weights
                    .values
                    .iter()
                    .skip(target)
                    .step_by(weights.count.max(1))
                    .copied()
                    .collect();
                let frames = Frames::new(times.clone(), values);
                self.morph_binds(node, target as u32, 1.0)
                    .into_iter()
                    .map(move |bind| Moved {
                        target: AnimationTarget::Morph { morph: bind.morph },
                        interpolation: interpolation_of(weights.interpolation),
                        frames: frames.clone(),
                    })
            })
            .collect()
    }

    fn property(&self, node: rikka_model_core::NodeId, track: &PropertyTrack) -> Vec<Moved> {
        match track {
            PropertyTrack::Visibility(switches) => self
                .nodes
                .get(&node)
                .into_iter()
                .flatten()
                .map(|part| Moved {
                    target: AnimationTarget::Visibility { part: part.clone() },
                    interpolation: KeyInterpolation::Step,
                    frames: Frames {
                        times: switches.times.clone().into(),
                        values: switches
                            .values
                            .iter()
                            .map(|&shown| f32::from(shown))
                            .collect(),
                    },
                })
                .collect(),
            PropertyTrack::Number { name, curve } => vec![Moved {
                target: AnimationTarget::Number { name: name.clone() },
                interpolation: interpolation_of(curve.interpolation),
                frames: Frames::new(curve.times.clone(), curve.values.clone()),
            }],
            _ => Vec::new(),
        }
    }
}

fn moved(track: &Track, bone: ElementRef, above: Mat4, own: Mat4) -> Moved {
    let turn = Transform::from_matrix(above).rotation;
    let linear = Mat3::from_mat4(above);
    let shrink = Transform::from_matrix(above).scale / Transform::from_matrix(own).scale;
    let rotated = |value: Quat| Vec4::from(turn * value).to_array();
    match track {
        Track::Translation(curve) => Moved {
            target: AnimationTarget::Translation { bone },
            interpolation: interpolation_of(curve.interpolation),
            frames: frames(
                curve,
                |value| above.transform_point3(value).to_array(),
                |tangent| (linear * tangent).to_array(),
            ),
        },
        Track::Rotation(curve) => Moved {
            target: AnimationTarget::Rotation { bone },
            interpolation: interpolation_of(curve.interpolation),
            frames: frames(curve, rotated, rotated),
        },
        Track::Scale(curve) => Moved {
            target: AnimationTarget::Scale { bone },
            interpolation: interpolation_of(curve.interpolation),
            frames: frames(
                curve,
                |value: Vec3| (value * shrink).to_array(),
                |tangent: Vec3| (tangent * shrink).to_array(),
            ),
        },
        Track::Weights(_) => unreachable!("weights are read as morphs"),
    }
}
