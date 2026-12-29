use std::collections::BTreeMap;
use std::sync::Arc;

use rikka_effects::Effect;

use crate::placement::finite;

/// What a slot does to the picture of its clip.
#[derive(Clone, Debug, PartialEq)]
pub enum Process {
    Effect(Effect),
    Shader(Shader),
}

/// A program of the project's own that paints over the picture, written in Slang.
#[derive(Clone, Debug, PartialEq)]
pub struct Shader {
    pub name: Arc<str>,
    pub code: Arc<str>,
    pub knobs: BTreeMap<String, f32>,
    pub seed: u32,
    /// How far around the picture it may paint, in pixels.
    pub reach: f32,
    /// How many frames of it were cut away before the clip begins.
    pub since: i64,
}

impl Shader {
    /// The farthest a shader may paint around its picture.
    pub const FARTHEST: f32 = 1024.0;

    #[must_use]
    pub fn new(name: impl Into<Arc<str>>, code: impl Into<Arc<str>>) -> Shader {
        Shader {
            name: name.into(),
            code: code.into(),
            knobs: BTreeMap::new(),
            seed: 0,
            reach: 0.0,
            since: 0,
        }
    }

    /// The frame of its own time that `local` frames into the clip shows.
    #[must_use]
    pub fn frame(&self, local: i64) -> i64 {
        self.since + local
    }
}

impl From<Effect> for Process {
    fn from(effect: Effect) -> Process {
        Process::Effect(effect)
    }
}

impl From<Shader> for Process {
    fn from(shader: Shader) -> Process {
        Process::Shader(shader)
    }
}

impl Process {
    #[must_use]
    pub fn effect(&self) -> Option<&Effect> {
        match self {
            Process::Effect(effect) => Some(effect),
            Process::Shader(_) => None,
        }
    }

    #[must_use]
    pub fn shader(&self) -> Option<&Shader> {
        match self {
            Process::Effect(_) => None,
            Process::Shader(shader) => Some(shader),
        }
    }

    /// The names of the numbers that can be keyed.
    pub fn knobs(&self) -> impl Iterator<Item = &str> {
        let (effect, shader) = match self {
            Process::Effect(effect) => (Some(effect.knobs().iter().map(|knob| knob.key)), None),
            Process::Shader(shader) => (None, Some(shader.knobs.keys().map(String::as_str))),
        };
        effect
            .into_iter()
            .flatten()
            .chain(shader.into_iter().flatten())
    }

    #[must_use]
    pub fn value(&self, knob: &str) -> Option<f32> {
        match self {
            Process::Effect(effect) => effect.value(knob),
            Process::Shader(shader) => shader.knobs.get(knob).copied(),
        }
    }

    /// Turns a knob, and tells whether there is one of that name.
    pub fn set(&mut self, knob: &str, value: f32) -> bool {
        match self {
            Process::Effect(effect) => effect.set(knob, value),
            Process::Shader(shader) => match shader.knobs.get_mut(knob) {
                Some(held) => {
                    *held = finite(value);
                    true
                }
                None => false,
            },
        }
    }

    /// The nearest value a knob may have, or nothing when there is no such knob.
    #[must_use]
    pub fn clamped(&self, knob: &str, value: f32) -> Option<f32> {
        match self {
            Process::Effect(effect) => {
                let known = effect.knobs().iter().find(|known| known.key == knob)?;
                Some(known.scale.clamp(value))
            }
            Process::Shader(shader) => shader.knobs.contains_key(knob).then(|| finite(value)),
        }
    }

    /// Whether both do the same with other settings, so that keys of one fit the other.
    #[must_use]
    pub fn is_kin(&self, other: &Process) -> bool {
        match (self, other) {
            (Process::Effect(one), Process::Effect(other)) => one.kind() == other.kind(),
            (Process::Shader(one), Process::Shader(other)) => {
                one.knobs.keys().eq(other.knobs.keys())
            }
            _ => false,
        }
    }

    pub(crate) fn begun_at(&self, frame: i64) -> Process {
        match self {
            Process::Effect(_) => self.clone(),
            Process::Shader(shader) => Process::Shader(Shader {
                since: shader.since + frame,
                ..shader.clone()
            }),
        }
    }

    pub(crate) fn checked(self) -> Process {
        match self {
            Process::Effect(effect) => Process::Effect(effect.checked()),
            Process::Shader(shader) => Process::Shader(Shader {
                knobs: shader
                    .knobs
                    .into_iter()
                    .map(|(name, value)| (name, finite(value)))
                    .collect(),
                reach: finite(shader.reach).clamp(0.0, Shader::FARTHEST),
                ..shader
            }),
        }
    }
}
