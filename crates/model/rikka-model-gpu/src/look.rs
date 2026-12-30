use rikka_gpu::Filtering;
use rikka_model_core::{
    Alpha, Material, Model, Pbr, Sampler, Shading, Toon, ToonFlavor, ToonSurface,
};
use rikka_renderer_3d::{
    Cull, MaterialDesc, MaterialState, MaterialTemplate, TextureBinding, Value,
};
use rikka_shader_presets::import;

use crate::materials::{self, Bindings, Described};

const ANIME: &str = "anime";
const LINE_WIDTH: f32 = 0.0009;

/// How the materials of a model shade.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ModelLook {
    /// As the model's own format describes them.
    #[default]
    Imported,
    /// As current anime games draw their characters, whatever the materials were made for.
    ///
    /// Physically based materials take part, told apart by their names; unlit ones keep the
    /// color they were painted in. It is meant for a frame with a look, whose depth layers it
    /// reads for the hair shadow and the rim.
    Anime,
}

impl ModelLook {
    fn is_anime_on(self, material: &Material) -> bool {
        self == Self::Anime && !matches!(material.shading, Shading::Unlit(_))
    }

    pub(crate) fn surface(self, model: &Model, material: &Material) -> Option<ToonSurface> {
        material.surface().or_else(|| {
            let picture = || {
                let texture = model.textures.get(material.textures.base_color?.index())?;
                let image = model.images.get(texture.image.index())?;
                Some(image.name.as_str())
            };
            self.is_anime_on(material)
                .then(|| ToonSurface::classify(&material.name, picture()))
        })
    }

    pub(crate) fn outlined(
        self,
        material: &Material,
        surface: Option<ToonSurface>,
        has_authored_lines: bool,
    ) -> bool {
        if !self.is_anime_on(material) || has_authored_lines {
            return materials::outlined(material);
        }
        let is_drawn_part = !matches!(
            surface,
            Some(ToonSurface::Eye | ToonSurface::Lash | ToonSurface::Mouth | ToonSurface::Blush)
        );
        is_drawn_part && self.state(material, surface).depth_write
    }

    pub(crate) fn state(self, material: &Material, surface: Option<ToonSurface>) -> MaterialState {
        let state = materials::state(material);
        let is_blended = material.alpha == Alpha::Blend;
        match (self.is_anime_on(material), surface) {
            (true, Some(ToonSurface::Eye | ToonSurface::Lash)) if is_blended => {
                state.depth(true, true)
            }
            _ => state,
        }
    }

    pub(crate) fn outline_state(
        self,
        material: &Material,
        surface: Option<ToonSurface>,
    ) -> MaterialState {
        self.state(material, surface)
            .cull(Cull::Front)
            .shadows(false, false)
    }

    pub(crate) fn values(
        self,
        material: &Material,
        surface: Option<ToonSurface>,
        has_surface_map: bool,
    ) -> Vec<(&'static str, Value)> {
        match (self, material.shading) {
            (Self::Anime, Shading::Toon(toon)) => drawn_values(material, &toon),
            (Self::Anime, Shading::Pbr(pbr)) => {
                physical_values(material, &pbr, surface.unwrap_or_default())
            }
            (Self::Imported, _) | (Self::Anime, Shading::Unlit(_)) => {
                materials::values(material, has_surface_map)
            }
        }
    }

    pub(crate) fn describe(
        self,
        material: &Material,
        surface: Option<ToonSurface>,
        bindings: &Bindings,
        filtering: impl Fn(Sampler) -> Filtering,
    ) -> Described {
        let template = match self.is_anime_on(material) {
            true => prebuilt(ANIME),
            false => materials::template(material),
        };
        let schema = template.schema();
        let mut desc = MaterialDesc::new(&template)
            .state(self.state(material, surface))
            .alpha_cutoff(materials::cutoff(material));
        if let Some(class) = surface.map(materials::class_preset)
            && schema.presets().contains(class.preset())
        {
            desc = desc.preset(class.preset())?;
        }
        let known = |name: &str| schema.parameter(name).is_some();
        for (name, value) in self.values(material, surface, bindings.orm.texture.is_some()) {
            if known(name) {
                desc.set(name, value)?;
            }
        }
        let mut named = bindings.named(material.shading);
        if let (Self::Anime, Shading::Pbr(_)) = (self, material.shading) {
            named.push((import::BASE_TEXTURE, bindings.albedo));
        }
        for (name, binding) in named {
            if !known(name) {
                continue;
            }
            let texture = binding
                .texture
                .map(|texture| TextureBinding::new(texture, filtering(binding.sampler)));
            desc.set(name, texture)?;
        }
        Ok(desc)
    }

    pub(crate) fn describe_outline(
        self,
        body: &MaterialDesc,
        material: &Material,
        surface: Option<ToonSurface>,
    ) -> MaterialDesc {
        body.clone()
            .state(self.outline_state(material, surface))
            .hull()
    }
}

pub(crate) fn prebuilt(key: &str) -> MaterialTemplate {
    rikka_shader_presets_gpu::template(key)
        .unwrap_or_else(|| panic!("the {key} shader preset is prebuilt"))
}

fn drawn_values(material: &Material, toon: &Toon) -> Vec<(&'static str, Value)> {
    let mut values = materials::toon_values(material, toon);
    let line = match toon.outline.width.width() > 0.0 {
        true => LINE_WIDTH,
        false => 0.0,
    };
    let authored = match toon.flavor {
        ToonFlavor::MToon => 1.0,
        ToonFlavor::Mmd => 0.0,
    };
    values.extend([
        (import::OUTLINE_WIDTH, line.into()),
        ("outline_width_mode", Value::Enum("world".into())),
        ("shade_authored", authored.into()),
    ]);
    values
}

fn physical_values(
    material: &Material,
    pbr: &Pbr,
    surface: ToonSurface,
) -> Vec<(&'static str, Value)> {
    let opacity = match material.alpha {
        Alpha::Opaque => 1.0,
        Alpha::Mask { .. } | Alpha::Blend => material.base_color.w,
    };
    let opacity = opacity * (1.0 - pbr.transmission.weight * (1.0 - pbr.metallic));
    let occlusion = match material.textures.occlusion {
        Some(_) => pbr.occlusion_strength,
        None => 0.0,
    };
    let mut values = vec![
        (
            import::BASE_COLOR,
            material.base_color.truncate().extend(opacity).into(),
        ),
        (import::NORMAL_SCALE, pbr.normal_scale.into()),
        (import::EMISSION_COLOR, material.emissive.into()),
        (import::OUTLINE_WIDTH, LINE_WIDTH.into()),
        ("base_metalness", pbr.metallic.into()),
        ("specular_roughness", pbr.roughness.into()),
        ("occlusion_strength", occlusion.into()),
    ];
    values.extend(materials::placement_values(material));
    values.extend(materials::see_through_values(surface));
    values
}
