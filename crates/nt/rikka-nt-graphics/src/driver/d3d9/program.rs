use std::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_shader::legacy::{Code, LegacyShader};
use rustc_hash::FxHashMap;

use crate::driver::immediate::shader::Shader;
use crate::gpu::Device;

pub(super) fn next_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug)]
pub(super) struct Program {
    pub(super) number: u64,
    pub(super) code: Code,
}

impl Program {
    pub(super) fn new(code: Code) -> Self {
        Self {
            number: next_number(),
            code,
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Shaders(FxHashMap<LegacyShader, Box<Shader>>);

impl Shaders {
    pub(super) fn get(&mut self, device: &'static Device, wanted: LegacyShader) -> &'static Shader {
        let shader = self.0.entry(wanted).or_insert_with_key(|wanted| {
            tracing::debug!(?wanted, "shader of Direct3D 9");
            Box::new(Shader::legacy(device, wanted.clone()))
        });
        unsafe { &*std::ptr::from_ref(&**shader) }
    }

    #[allow(
        clippy::vec_box,
        reason = "shaders stay where they are until they are freed"
    )]
    pub(super) fn forget(&mut self, code: &Code) -> Vec<Box<Shader>> {
        let is_of = |shader: &LegacyShader, _: &mut Box<Shader>| shader.code() == Some(code);
        self.0.extract_if(is_of).map(|(_, shader)| shader).collect()
    }

    pub(super) fn clear(&mut self) -> impl Iterator<Item = Box<Shader>> {
        std::mem::take(&mut self.0).into_values()
    }
}
