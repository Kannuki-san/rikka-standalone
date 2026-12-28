pub(in crate::driver) use rikka_nt_hazards::Phase;
use rikka_nt_hazards::{Access, Hazards, Phases};
use rikka_nt_shader::Stage;

use super::resource::Resource;

pub(super) fn phase_of(stage: Stage) -> Phase {
    match stage {
        Stage::Pixel => Phase::Pixels,
        Stage::Compute => Phase::Kernels,
        _ => Phase::Shapes,
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct Use<'a> {
    pub(super) resource: &'a Resource,
    access: Access,
}

impl<'a> Use<'a> {
    pub(in crate::driver) fn reading(resource: &'a Resource, phase: Phase) -> Self {
        Self {
            resource,
            access: Access::reading(phase),
        }
    }

    pub(in crate::driver) fn writing(resource: &'a Resource, phase: Phase) -> Self {
        Self {
            resource,
            access: Access::writing(phase),
        }
    }

    pub(super) fn needed(&self, hazards: &Hazards) -> Phases {
        hazards.needed(&self.resource.marks, self.access)
    }

    pub(super) fn note(&self, hazards: &mut Hazards) {
        hazards.note(&self.resource.marks, self.access);
    }
}
