use std::collections::HashMap;

use ash::vk;

use crate::format::Kernel;

#[derive(Debug)]
pub(crate) struct Kernels {
    set: vk::DescriptorSetLayout,
    pub(crate) layout: vk::PipelineLayout,
    made: HashMap<Kernel, vk::Pipeline>,
}

impl Kernels {
    pub(crate) unsafe fn new(device: &ash::Device) -> Result<Self, vk::Result> {
        let binding = |number, kind| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(number)
                .descriptor_type(kind)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let bindings = [
            binding(0, vk::DescriptorType::STORAGE_BUFFER),
            binding(1, vk::DescriptorType::STORAGE_IMAGE),
            binding(2, vk::DescriptorType::UNIFORM_BUFFER),
        ];
        let information = vk::DescriptorSetLayoutCreateInfo::default()
            .flags(vk::DescriptorSetLayoutCreateFlags::PUSH_DESCRIPTOR_KHR)
            .bindings(&bindings);
        let set = unsafe { device.create_descriptor_set_layout(&information, None) }?;
        let sets = [set];
        let information = vk::PipelineLayoutCreateInfo::default().set_layouts(&sets);
        let layout = unsafe { device.create_pipeline_layout(&information, None) }
            .inspect_err(|_| unsafe { device.destroy_descriptor_set_layout(set, None) })?;
        Ok(Self {
            set,
            layout,
            made: HashMap::new(),
        })
    }

    pub(crate) fn get(
        &mut self,
        device: &ash::Device,
        kernel: Kernel,
    ) -> Result<vk::Pipeline, vk::Result> {
        if let Some(pipeline) = self.made.get(&kernel) {
            return Ok(*pipeline);
        }
        let pipeline = unsafe { build(device, self.layout, kernel) }?;
        self.made.insert(kernel, pipeline);
        Ok(pipeline)
    }

    pub(crate) unsafe fn destroy(&mut self, device: &ash::Device) {
        unsafe {
            for (_, pipeline) in self.made.drain() {
                device.destroy_pipeline(pipeline, None);
            }
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set, None);
        }
    }
}

unsafe fn build(
    device: &ash::Device,
    layout: vk::PipelineLayout,
    kernel: Kernel,
) -> Result<vk::Pipeline, vk::Result> {
    let (shader, choices) = match kernel {
        Kernel::Astc {
            width,
            height,
            is_srgb,
        } => (
            &android_kernels::ASTC_COMP,
            vec![width, height, is_srgb.into()],
        ),
        Kernel::Etc { kind } => (&android_kernels::ETC_COMP, vec![kind]),
    };
    const WORD: usize = size_of::<u32>();
    let entries: Vec<_> = (0..choices.len())
        .map(|index| {
            vk::SpecializationMapEntry::default()
                .constant_id(index as u32)
                .offset((index * WORD) as u32)
                .size(WORD)
        })
        .collect();
    let bytes: Vec<u8> = choices.iter().flat_map(|word| word.to_ne_bytes()).collect();
    let choices = vk::SpecializationInfo::default()
        .map_entries(&entries)
        .data(&bytes);
    let words =
        rikka_spirv::words(shader.spirv).map_err(|_| vk::Result::ERROR_INITIALIZATION_FAILED)?;
    let information = vk::ShaderModuleCreateInfo::default().code(&words);
    let module = unsafe { device.create_shader_module(&information, None) }?;
    let stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(module)
        .name(c"main")
        .specialization_info(&choices);
    let information = vk::ComputePipelineCreateInfo::default()
        .stage(stage)
        .layout(layout);
    let made =
        unsafe { device.create_compute_pipelines(vk::PipelineCache::null(), &[information], None) };
    unsafe { device.destroy_shader_module(module, None) };
    made.map(|pipelines| pipelines[0])
        .map_err(|(_, error)| error)
}
