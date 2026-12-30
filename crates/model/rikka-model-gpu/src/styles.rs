use rikka_model_core::{MaterialId, ToonSurface};
use rikka_renderer::{Reclaimer, Renderer};
use rikka_renderer_3d::{
    MaterialDesc, MaterialId as GpuMaterial, MaterialTemplate, Reclaim3d, Three, Value,
};

use crate::error::{Error, Result};
use crate::gpu_model::GpuModel;
use crate::materials::Described;

#[derive(Debug)]
pub(crate) struct Dress {
    pub(crate) surface: Option<ToonSurface>,
    pub(crate) original: MaterialDesc,
    pub(crate) outlined: bool,
    pub(crate) styled: MaterialDesc,
    pub(crate) body: GpuMaterial,
    pub(crate) line: Option<GpuMaterial>,
}

impl Dress {
    pub(crate) fn new(
        renderer: &mut Renderer,
        original: MaterialDesc,
        outline: Option<MaterialDesc>,
        surface: Option<ToonSurface>,
    ) -> Result<Self> {
        let outlined = outline.is_some();
        let (body, line) = created(renderer, original.clone(), outline)?;
        Ok(Self {
            surface,
            styled: original.clone(),
            original,
            outlined,
            body,
            line,
        })
    }

    pub(crate) fn reclaim(self, reclaimer: &Reclaimer) {
        reclaimer.material(self.body);
        if let Some(line) = self.line {
            reclaimer.material(line);
        }
    }
}

fn created(
    renderer: &mut Renderer,
    body: MaterialDesc,
    outline: Option<MaterialDesc>,
) -> Result<(GpuMaterial, Option<GpuMaterial>)> {
    let mut three = renderer.three();
    let body = three.create_material(body).map_err(Error::material)?;
    let line = match outline.map(|outline| three.create_material(outline)) {
        Some(Ok(line)) => Some(line),
        Some(Err(error)) => {
            three.destroy_material(body);
            return Err(Error::material(error));
        }
        None => None,
    };
    Ok((body, line))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MaterialStyle<'a> {
    pub template: Option<&'a MaterialTemplate>,
    pub preset: Option<&'a str>,
    pub values: &'a [(&'a str, Value)],
    pub outline: Option<bool>,
}

impl GpuModel {
    #[must_use]
    pub fn base(&self, material: MaterialId) -> Option<&MaterialDesc> {
        self.dress(material).map(|dress| &dress.styled)
    }

    pub fn apply_style(
        &mut self,
        renderer: &mut Renderer,
        material: MaterialId,
        style: MaterialStyle<'_>,
    ) -> Result<()> {
        let base = self
            .dress(material)
            .ok_or(Error::NoMaterial(material.index()))?;
        let styled = styled(&base.original, style).map_err(Error::material)?;
        let drawn = with_values(styled.clone(), style.values).map_err(Error::material)?;
        let outline = style.outline.unwrap_or(base.outlined).then(|| {
            let described = self.model().material(material);
            self.look()
                .describe_outline(&drawn, described, base.surface)
        });
        let (body, line) = created(renderer, drawn, outline)?;
        self.replace(material, body, line, styled);
        Ok(())
    }

    pub fn set_values(
        &self,
        renderer: &mut Renderer,
        material: MaterialId,
        values: &[(&str, Value)],
    ) -> Result<()> {
        if self.dress(material).is_none() {
            return Err(Error::NoMaterial(material.index()));
        }
        renderer
            .three()
            .set_material_values(self.material(Some(material)), values)
            .map_err(Error::material)?;
        if let Some(outline) = self.outline(Some(material)) {
            renderer
                .three()
                .set_material_values(outline, values)
                .map_err(Error::material)?;
        }
        Ok(())
    }
}

fn styled(desc: &MaterialDesc, style: MaterialStyle<'_>) -> Described {
    let desc = match style.template {
        Some(template) if template != desc.template() => desc.to_template(template),
        _ => desc.clone(),
    };
    Ok(match style.preset {
        Some(preset) => desc.preset(preset)?,
        None => desc,
    })
}

fn with_values(mut desc: MaterialDesc, values: &[(&str, Value)]) -> Described {
    for (name, value) in values {
        desc.set(name, value.clone())?;
    }
    Ok(desc)
}
