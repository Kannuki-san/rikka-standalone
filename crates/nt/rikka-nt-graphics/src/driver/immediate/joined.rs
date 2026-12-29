use rikka_nt_shader::Stage;
use rikka_vulkan::vk;
use rustc_hash::FxHashMap;

use super::bound::GRAPHICS_STAGES;
use super::program::{Program, joined_library};
use super::shader::Shader;
use crate::driver::stage_flags;
use crate::gpu::{Attachments, Code, Device, Error, Part, StageCode};

type Numbers = [u64; GRAPHICS_STAGES];
type Key = (Numbers, usize);

pub(in crate::driver) type Stages = [Option<&'static Shader>; GRAPHICS_STAGES];

#[derive(Debug)]
struct Targets {
    attachments: Attachments,
    library: Option<vk::Pipeline>,
}

#[derive(Debug, Default)]
pub(in crate::driver) struct Pipelines {
    known: FxHashMap<Key, vk::Pipeline>,
    shapes: FxHashMap<Numbers, vk::Pipeline>,
    targets: Vec<Targets>,
    current: usize,
    vertices: Option<vk::Pipeline>,
    no_pixels: Option<vk::Pipeline>,
}

fn found_or_made(
    place: &mut Option<vk::Pipeline>,
    make: impl FnOnce() -> Result<vk::Pipeline, Error>,
) -> Result<vk::Pipeline, Error> {
    if let Some(known) = place {
        return Ok(*known);
    }
    Ok(*place.insert(make()?))
}

fn library_of(shader: &'static Shader) -> Result<vk::Pipeline, Error> {
    match shader.made().map(|made| made.program) {
        Some(Program::Library(library)) => Ok(library),
        _ => Err(Error::NoGpu),
    }
}

impl Pipelines {
    pub(in crate::driver) fn draw_to(&mut self, attachments: Attachments) -> bool {
        let is_same = |known: &Targets| known.attachments == attachments;
        if self.targets.get(self.current).is_some_and(is_same) {
            return false;
        }
        let known = self.targets.iter().position(is_same);
        self.current = known.unwrap_or_else(|| {
            self.targets.push(Targets {
                attachments,
                library: None,
            });
            self.targets.len() - 1
        });
        true
    }

    pub(in crate::driver) fn of(
        &mut self,
        device: &Device,
        stages: &Stages,
    ) -> Result<vk::Pipeline, Error> {
        let numbers = stages.map(|shader| shader.map_or(0, |shader| shader.number));
        let key = (numbers, self.current);
        if let Some(known) = self.known.get(&key) {
            return Ok(*known);
        }
        let empty = Code::NONE;
        let vertices = found_or_made(&mut self.vertices, || device.library(Part::Vertices, empty))?;
        let shapes = self.shapes(device, stages, numbers)?;
        let pixels = match stages[Stage::Pixel as usize] {
            Some(shader) => library_of(shader)?,
            None => found_or_made(&mut self.no_pixels, || device.library(Part::Pixels, empty))?,
        };
        let Targets {
            attachments,
            library,
        } = &mut self.targets[self.current];
        let targets = found_or_made(library, || {
            device.library(Part::Targets(attachments), empty)
        })?;
        let pipeline = device.link(&[vertices, shapes, pixels, targets])?;
        self.known.insert(key, pipeline);
        Ok(pipeline)
    }

    fn shapes(
        &mut self,
        device: &Device,
        stages: &Stages,
        numbers: Numbers,
    ) -> Result<vk::Pipeline, Error> {
        let before_pixels: Vec<&'static Shader> = { stages.iter().flatten() }
            .filter(|shader| shader.stage != Stage::Pixel)
            .copied()
            .collect();
        if let [shader] = before_pixels[..] {
            return library_of(shader);
        }
        let mut key = numbers;
        key[Stage::Pixel as usize] = 0;
        if let Some(known) = self.shapes.get(&key) {
            return Ok(*known);
        }
        let shaders = { before_pixels.iter() }
            .map(|shader| {
                let made = shader.made().ok_or(Error::NoGpu)?;
                let mappings = made.uses.mappings(device, shader.stage);
                Ok((stage_flags(shader.stage), shader.spirv()?, mappings))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let stages: Vec<_> = { shaders.iter() }
            .map(|(stage, words, mappings)| StageCode {
                stage: *stage,
                words,
                mappings,
            })
            .collect();
        let library = joined_library(device, &stages)?;
        self.shapes.insert(key, library);
        Ok(library)
    }

    pub(in crate::driver) fn forget(&mut self, gone: &[u64]) -> Vec<vk::Pipeline> {
        let is_gone = |numbers: &Numbers| numbers.iter().any(|number| gone.contains(number));
        let linked = self.known.extract_if(|(numbers, _), _| is_gone(numbers));
        let mut pipelines: Vec<_> = linked.map(|(_, pipeline)| pipeline).collect();
        let shapes = self.shapes.extract_if(|numbers, _| is_gone(numbers));
        pipelines.extend(shapes.map(|(_, library)| library));
        pipelines
    }

    pub(in crate::driver) fn destroy(&mut self, device: &Device) {
        let linked = self.known.drain().map(|(_, pipeline)| pipeline);
        let shapes = self.shapes.drain().map(|(_, library)| library);
        let targets = self.targets.drain(..).filter_map(|known| known.library);
        let alone = [self.vertices.take(), self.no_pixels.take()];
        let all = linked.chain(shapes).chain(targets);
        for pipeline in all.chain(alone.into_iter().flatten()) {
            unsafe { device.raw.destroy_pipeline(pipeline) };
        }
    }
}
