use ash::vk;
use rustc_hash::FxHashMap;

use super::bound::GRAPHICS_STAGES;
use super::shader::Shader;
use crate::driver::stage_flags;
use crate::gpu::{Attachments, Device, Error};

type Key = ([u64; GRAPHICS_STAGES], usize);

pub(in crate::driver) type Stages = [Option<&'static Shader>; GRAPHICS_STAGES];

#[derive(Debug, Default)]
pub(in crate::driver) struct Pipelines {
    known: FxHashMap<Key, vk::Pipeline>,
    attachments: Vec<Attachments>,
    current: usize,
}

impl Pipelines {
    pub(in crate::driver) fn draw_to(&mut self, attachments: Attachments) -> bool {
        if self.attachments.get(self.current) == Some(&attachments) {
            return false;
        }
        let known = self.attachments.iter().position(|one| *one == attachments);
        self.current = known.unwrap_or_else(|| {
            self.attachments.push(attachments);
            self.attachments.len() - 1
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
        let stages = stages
            .iter()
            .flatten()
            .map(|shader| Ok((stage_flags(shader.stage), shader.spirv()?)))
            .collect::<Result<Vec<_>, Error>>()?;
        let attachments = &self.attachments[self.current];
        let layout = device.descriptors.graphics;
        let pipeline = device.graphics_pipeline(&stages, attachments, layout)?;
        self.known.insert(key, pipeline);
        Ok(pipeline)
    }

    pub(in crate::driver) fn forget(&mut self, gone: &[u64]) -> Vec<vk::Pipeline> {
        self.known
            .extract_if(|(numbers, _), _| numbers.iter().any(|number| gone.contains(number)))
            .map(|(_, pipeline)| pipeline)
            .collect()
    }

    pub(in crate::driver) fn destroy(&mut self, device: &Device) {
        for (_, pipeline) in self.known.drain() {
            unsafe { device.raw.destroy_pipeline(pipeline, None) };
        }
    }
}
