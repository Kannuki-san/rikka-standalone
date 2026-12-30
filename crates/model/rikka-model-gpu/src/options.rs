use rikka_gpu::Filtering;

use crate::look::ModelLook;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub struct UploadOptions {
    pub anisotropic: bool,
    pub max_texture_size: Option<u32>,
    pub look: ModelLook,
    /// Bakes what outlines need into every mesh that some [`ModelLook`] outlines, so that the
    /// look may change later.
    pub outlining: bool,
}

impl Default for UploadOptions {
    fn default() -> Self {
        Self {
            anisotropic: true,
            max_texture_size: None,
            look: ModelLook::Imported,
            outlining: false,
        }
    }
}

impl UploadOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn anisotropic(mut self, anisotropic: bool) -> Self {
        self.anisotropic = anisotropic;
        self
    }

    pub fn max_texture_size(mut self, size: Option<u32>) -> Self {
        self.max_texture_size = size;
        self
    }

    pub fn look(mut self, look: ModelLook) -> Self {
        self.look = look;
        self
    }

    pub fn outlining(mut self, outlining: bool) -> Self {
        self.outlining = outlining;
        self
    }

    pub(crate) fn filtering(&self, sampler: rikka_model_core::Sampler) -> Filtering {
        use rikka_model_core::{Filter, Wrap};

        let clamps = sampler.wrap_u == Wrap::Clamp && sampler.wrap_v == Wrap::Clamp;
        match (sampler.filter, clamps, self.anisotropic) {
            (Filter::Linear, false, true) => Filtering::AnisotropicRepeat,
            (Filter::Linear, false, false) => Filtering::LinearRepeat,
            (Filter::Linear, true, _) => Filtering::LinearClamp,
            (Filter::Nearest, false, _) => Filtering::NearestRepeat,
            (Filter::Nearest, true, _) => Filtering::NearestClamp,
        }
    }
}
