use rikka_vulkan::vk;

use crate::core::device::RenderDevice;
use crate::error::{Error, Result};

/// The words of a shader on their way into a pipeline.
#[derive(Debug)]
pub struct ShaderCode(Vec<u32>);

impl ShaderCode {
    pub fn new(spirv: &[u8]) -> Result<Self> {
        tracing::debug!(
            target: "rikka_renderer::pipelines",
            shader = format_args!("{:#018x}", rikka_spirv::content_hash(spirv)),
            "compiling shader"
        );
        rikka_spirv::words(spirv).map(Self).map_err(malformed)
    }

    /// What tells a pipeline the code and where its descriptors are.
    pub fn linked<'a>(&'a self, device: &'a RenderDevice) -> LinkedShader<'a> {
        LinkedShader {
            code: vk::ShaderModuleCreateInfo::default().code(&self.0),
            mappings: vk::ShaderDescriptorSetAndBindingMappingInfoEXT::default()
                .mappings(device.mappings()),
        }
    }
}

/// A shader with the places of its descriptors.
#[derive(Debug)]
pub struct LinkedShader<'a> {
    code: vk::ShaderModuleCreateInfo<'a>,
    mappings: vk::ShaderDescriptorSetAndBindingMappingInfoEXT<'a>,
}

impl<'a> LinkedShader<'a> {
    pub fn stage(
        &'a mut self,
        stage: vk::ShaderStageFlags,
    ) -> vk::PipelineShaderStageCreateInfo<'a> {
        vk::PipelineShaderStageCreateInfo::default()
            .stage(stage)
            .name(c"main")
            .push_next(&mut self.code)
            .push_next(&mut self.mappings)
    }
}

pub fn malformed(error: rikka_spirv::Error) -> Error {
    Error::InvalidShader(format!("not SPIR-V: {error}"))
}
