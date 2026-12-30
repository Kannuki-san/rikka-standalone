use rikka_model_core::MaterialId;
use rikka_model_core::glam::Vec4;
use rikka_renderer::{Reclaimer, Renderer};
use rikka_renderer_3d::Three;
use rikka_renderer_3d::{
    BuiltinTemplate, MaterialDesc, MaterialId as GpuMaterial, MaterialState, MaterialTemplate,
    Reclaim3d,
};

use crate::error::{Error, Result};
use crate::gpu_model::GpuModel;

#[derive(Debug)]
pub struct Restyle {
    template: MaterialTemplate,
    materials: Vec<GpuMaterial>,
    fallback: Option<GpuMaterial>,
    reclaimer: Reclaimer,
}

impl Restyle {
    #[must_use]
    pub fn template(&self) -> &MaterialTemplate {
        &self.template
    }

    pub(crate) fn material(&self, material: Option<MaterialId>) -> Option<GpuMaterial> {
        material
            .and_then(|id| self.materials.get(id.index()).copied())
            .or(self.fallback)
    }
}

impl Drop for Restyle {
    fn drop(&mut self) {
        for material in self.materials.drain(..).chain(self.fallback.take()) {
            self.reclaimer.material(material);
        }
    }
}
impl GpuModel {
    /// Every edge of the model as a line of one color, to be drawn over it.
    pub fn wireframe(&self, renderer: &mut Renderer, color: Vec4) -> Result<Restyle> {
        let template = MaterialTemplate::builtin(BuiltinTemplate::Unlit);
        let desc = MaterialDesc::new(&template)
            .state(MaterialState::wireframe().double_sided())
            .with("base_color", color)
            .map_err(Error::material)?;
        let lines = renderer.three().create_material(desc);
        Ok(Restyle {
            template,
            materials: Vec::new(),
            fallback: Some(lines.map_err(Error::material)?),
            reclaimer: self.reclaimer(),
        })
    }

    pub fn restyle(&self, renderer: &mut Renderer, template: &MaterialTemplate) -> Result<Restyle> {
        let mut restyle = Restyle {
            template: template.clone(),
            materials: Vec::with_capacity(self.dresses().len()),
            fallback: None,
            reclaimer: self.reclaimer(),
        };
        for dress in self.dresses() {
            let created = renderer
                .three()
                .create_material(dress.original.to_template(template));
            restyle.materials.push(created.map_err(Error::material)?);
        }
        Ok(restyle)
    }
}
