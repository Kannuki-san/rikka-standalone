use rikka_effects::Effect;
use rikka_image_edit::{GaussianBlur, Program, Recipe, Step};
use rikka_video_project::{Clip, Process, Rate, Shader, sampled};

use crate::error::{Error, Result};
use crate::overrides::Overrides;

const PAD_STEP: u32 = 8;
const MAX_PAD: u32 = 2048;
const BLUR_REACH: f32 = 3.0;

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Steps(Recipe),
    Program(Program),
}

/// Where the picture itself lies on a canvas with room around it, in full-size pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lie {
    pub(crate) corner: [f32; 2],
    pub(crate) size: [f32; 2],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Stack {
    parts: Vec<Part>,
    reach: f32,
}

impl Stack {
    pub(crate) fn sample(
        clip: &Clip,
        frame: i64,
        rate: Rate,
        overrides: &Overrides,
    ) -> Result<Stack> {
        let local = clip.local(frame);
        let processes = match overrides.effects(clip.id()) {
            Some(slots) => sampled(slots, local as f64),
            None => clip.effects_at(frame),
        };
        let mut stack = Stack::default();
        for process in &processes {
            match process {
                Process::Effect(effect) => stack.treat(effect),
                Process::Shader(shader) => stack.run(shader, local, rate)?,
            }
        }
        Ok(stack)
    }

    fn treat(&mut self, effect: &Effect) {
        let recipe = effect.recipe();
        if recipe.is_empty() {
            return;
        }
        self.reach += effect.padding().max(0.0);
        self.parts.push(Part::Steps(recipe));
    }

    fn run(&mut self, shader: &Shader, local: i64, rate: Rate) -> Result<()> {
        let knobs: Vec<(String, f32)> = shader
            .knobs
            .iter()
            .map(|(name, value)| (name.clone(), *value))
            .collect();
        let compiled =
            rikka_pixel_shader::compile(&shader.code, &knobs).map_err(|reason| Error::Shader {
                name: shader.name.to_string(),
                reason,
            })?;
        let seconds = match compiled.is_moving() {
            true => (shader.frame(local) as f64 / rate.per_second()) as f32,
            false => 0.0,
        };
        let program = compiled.program().seed(shader.seed).time(seconds);
        self.reach += shader.reach;
        self.parts.push(Part::Program(program));
        Ok(())
    }

    pub(crate) fn blurred(mut self, sigma: f32) -> Stack {
        if sigma > 0.0 && sigma.is_finite() {
            let blur = Recipe::new().then(Step::new(GaussianBlur::new(sigma)));
            self.parts.push(Part::Steps(blur));
            self.reach += sigma * BLUR_REACH;
        }
        self
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    pub(crate) fn reach(&self) -> f32 {
        self.reach
    }

    /// The steps at `factor` output pixels for one, on a picture that lies on its canvas as told.
    pub(crate) fn recipe(&self, factor: f32, lie: Option<Lie>) -> Recipe {
        let mut whole = Recipe::new();
        for part in &self.parts {
            let part = match part {
                Part::Steps(steps) => steps.scaled(factor),
                Part::Program(program) => {
                    let program = match lie {
                        Some(lie) => program.clone().within(lie.corner, lie.size),
                        None => program.clone(),
                    };
                    Recipe::new().then(Step::new(program)).scaled(factor)
                }
            };
            for step in part.steps() {
                whole.push(step.clone());
            }
        }
        whole
    }

    pub(crate) fn padding(&self, factor: f32) -> u32 {
        let reach = self.reach * factor;
        if reach <= 0.0 || !reach.is_finite() {
            return 0;
        }
        ((reach.ceil() as u32).div_ceil(PAD_STEP) * PAD_STEP).min(MAX_PAD)
    }
}
