use std::sync::Arc;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::User;
use rikka_nt_shader::{RangeKind, RootConstants, RootRange, RootSampler, RootView, Roots, Stage};
use rikka_vulkan::vk;

use super::device::Owner;
use crate::driver::result;
use crate::driver::slot::Slot;
use crate::gpu::{Device, Error, Mappings, SamplerKey};
use crate::kmt::structures;

structures! {
    CreateSignature {
        version: u32,
        padding: u32,
        signature: u64,
        mask: u32,
        end: u32,
    }
    Signature {
        parameter_count: u32,
        padding: u32,
        parameters: u64,
        sampler_count: u32,
        more_padding: u32,
        samplers: u64,
        flags: u32,
        end: u32,
    }
    Parameter {
        kind: u32,
        padding: u32,
        words: [u32; 4],
        visibility: u32,
        end: u32,
    }
    Range {
        kind: u32,
        count: u32,
        first: u32,
        space: u32,
        flags: u32,
        offset: u32,
    }
    FixedSampler {
        filter: u32,
        address: [u32; 3],
        bias: u32,
        anisotropy: u32,
        compare: u32,
        border: u32,
        least_level: u32,
        greatest_level: u32,
        register: u32,
        space: u32,
        visibility: u32,
    }
}

const VISIBILITIES: usize = 8;
const CONSTANT_VIEW: u32 = 2;
const ADDRESS_WORDS: u32 = 2;

#[derive(Clone, Copy, Debug)]
pub(super) struct Argument {
    pub(super) at: u32,
}

#[derive(Debug)]
pub(super) struct RootSignature {
    pub(super) mappings: Mappings,
    pub(super) arguments: Vec<Argument>,
    pub(super) len: u32,
    stages: [Arc<Roots>; VISIBILITIES],
    pub(super) samplers: Vec<SamplerKey>,
}

fn visibility_of(stage: Stage) -> usize {
    match stage {
        Stage::Vertex => 1,
        Stage::Hull => 2,
        Stage::Domain => 3,
        Stage::Geometry => 4,
        Stage::Pixel => 5,
        Stage::Amplification => 6,
        Stage::Mesh => 7,
        _ => 0,
    }
}

struct Reader {
    stages: [Roots; VISIBILITIES],
    arguments: Vec<Argument>,
    len: u32,
    leading: Option<u32>,
}

impl Reader {
    fn for_seeing(&mut self, visibility: u32, change: impl Fn(&mut Roots)) {
        for (number, stage) in self.stages.iter_mut().enumerate() {
            if visibility == 0 || visibility as usize == number {
                change(stage);
            }
        }
    }

    fn take(&mut self, words: u32) -> u32 {
        let at = self.len;
        self.arguments.push(Argument { at });
        self.len += words;
        at
    }

    fn take_constant_view(&mut self) -> u32 {
        let Some(next) = &mut self.leading else {
            return self.take(ADDRESS_WORDS);
        };
        let at = *next;
        *next += ADDRESS_WORDS;
        self.arguments.push(Argument { at });
        at
    }

    fn parameter(&mut self, parameter: &Parameter) -> Result<(), NtStatus> {
        const TABLE: u32 = 0;
        const CONSTANTS: u32 = 1;
        const READ_VIEW: u32 = 3;
        let [first, second, low, high] = parameter.words;
        match parameter.kind {
            TABLE => {
                let at = self.take(1);
                let ranges = User::<Range>::new(u64::from(high) << 32 | u64::from(low));
                self.table(at, first, ranges, parameter.visibility)
            }
            CONSTANTS => {
                let at = self.take(low);
                let constants = RootConstants {
                    register: first,
                    space: second,
                    at,
                    count: low,
                };
                self.for_seeing(parameter.visibility, |roots| {
                    roots.constants.push(constants);
                });
                Ok(())
            }
            kind => {
                let view = RootView {
                    kind: match kind {
                        CONSTANT_VIEW => RangeKind::Constants,
                        READ_VIEW => RangeKind::Read,
                        _ => RangeKind::Change,
                    },
                    register: first,
                    space: second,
                    at: if kind == CONSTANT_VIEW {
                        self.take_constant_view()
                    } else {
                        self.take(ADDRESS_WORDS)
                    },
                };
                self.for_seeing(parameter.visibility, |roots| roots.views.push(view));
                Ok(())
            }
        }
    }

    fn table(
        &mut self,
        at: u32,
        count: u32,
        ranges: User<Range>,
        visibility: u32,
    ) -> Result<(), NtStatus> {
        const BEHIND_LAST: u32 = u32::MAX;
        let mut next = 0;
        for index in 0..count as usize {
            let range = ranges.at(index).read()?;
            let offset = if range.offset == BEHIND_LAST {
                next
            } else {
                range.offset
            };
            next = offset.saturating_add(range.count);
            let range = RootRange {
                kind: match range.kind {
                    0 => RangeKind::Read,
                    1 => RangeKind::Change,
                    2 => RangeKind::Constants,
                    _ => RangeKind::Sampler,
                },
                space: range.space,
                first: range.first,
                count: range.count,
                at,
                offset,
            };
            self.for_seeing(visibility, |roots| roots.ranges.push(range));
        }
        Ok(())
    }
}

fn sampler_key(sampler: &FixedSampler) -> SamplerKey {
    const OPAQUE_BLACK: u32 = 1;
    const OPAQUE_WHITE: u32 = 2;
    let one = 1f32.to_bits();
    SamplerKey {
        filter: sampler.filter,
        address: sampler.address,
        bias: sampler.bias,
        anisotropy: sampler.anisotropy,
        compare: sampler.compare,
        border: match sampler.border {
            OPAQUE_BLACK => [0, 0, 0, one],
            OPAQUE_WHITE => [one; 4],
            _ => [0; 4],
        },
        least_level: sampler.least_level,
        greatest_level: sampler.greatest_level,
    }
}

impl RootSignature {
    fn new(device: &Device, request: &CreateSignature) -> Result<Self, Error> {
        const VERSION_1_1: u32 = 2;
        const LOCAL: u32 = 0x80;
        let signature = User::<Signature>::new(request.signature).read()?;
        let parameters = User::<Parameter>::new(signature.parameters);
        let parameters = (0..signature.parameter_count as usize)
            .map(|index| parameters.at(index).read())
            .collect::<Result<Vec<_>, _>>()?;
        let is_local = signature.flags & LOCAL != 0;
        let constant_views = { parameters.iter() }
            .filter(|parameter| parameter.kind == CONSTANT_VIEW)
            .count() as u32;
        let mut reader = Reader {
            stages: std::array::from_fn(|_| Roots::default()),
            arguments: Vec::new(),
            len: if is_local {
                0
            } else {
                constant_views * ADDRESS_WORDS
            },
            leading: (!is_local).then_some(0),
        };
        for parameter in &parameters {
            reader.parameter(parameter)?;
        }
        let step = if request.version == VERSION_1_1 {
            size_of::<FixedSampler>()
        } else {
            size_of::<FixedSampler>() + size_of::<u32>()
        };
        let mut samplers = Vec::new();
        for index in 0..signature.sampler_count {
            let at = signature.samplers + (index as usize * step) as u64;
            let sampler = User::<FixedSampler>::new(at).read()?;
            samplers.push(sampler_key(&sampler));
            let root = RootSampler {
                space: sampler.space,
                register: sampler.register,
                binding: index,
            };
            reader.for_seeing(sampler.visibility, |roots| roots.samplers.push(root));
        }
        Ok(Self {
            mappings: device.heaps.mappings(&samplers, &reader.stages)?,
            arguments: reader.arguments,
            len: reader.len,
            stages: reader.stages.map(Arc::new),
            samplers,
        })
    }

    pub(super) fn roots(&self, stage: Stage) -> Arc<Roots> {
        self.stages[visibility_of(stage)].clone()
    }
}

pub(super) fn push_range() -> vk::PushConstantRange {
    vk::PushConstantRange::default()
        .stage_flags(vk::ShaderStageFlags::ALL)
        .size(rikka_nt_shader::ROOT_WORDS * 4)
}

pub(super) fn create(
    owner: Owner,
    request: User<CreateSignature>,
    slot: Slot<RootSignature>,
) -> u32 {
    let made = || -> Result<(), Error> {
        let device = owner.get().ok_or(Error::NoGpu)?.gpu;
        let signature = RootSignature::new(device, &request.read()?)?;
        tracing::debug!(?signature, "root signature");
        Ok(slot.put(Some(Box::new(signature)))?)
    };
    result::made(made())
}

pub(super) fn destroy(owner: Owner, slot: Slot<RootSignature>) {
    drop((owner, slot.take()));
}

const _: () = assert!(size_of::<Parameter>() == 32);
const _: () = assert!(size_of::<Range>() == 24);
