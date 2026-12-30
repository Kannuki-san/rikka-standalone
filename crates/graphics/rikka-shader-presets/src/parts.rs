use rikka_shader_graph::{Builder, Input, NodeKind, Op, ParameterDecl, Wire};
use rikka_slang::{Hint, TextureKind};

use crate::{import, kit};

const MATCAP_VIEW_NORMAL: f32 = 1.0;
const EQUAL: f32 = 4.0;
const EQUAL_WITHIN: f32 = 0.25;

pub(crate) fn animated_uv(b: &mut Builder<'_>) -> Wire {
    let plain = b.input(Input::Uv);
    let mask_texture =
        b.parameter(kit::texture("uv_animation_mask_texture", TextureKind::Data).with_group("uv"));
    let mask = kit::sample_at(b, TextureKind::Data, &mask_texture, &plain);
    let mask = b.out(mask, "rgba");
    let mask = kit::channel(b, &mask, "z");
    let offset = b.parameter(kit::vector2("uv_offset", [0.0, 0.0]).with_group("uv"));
    let scale = b.parameter(kit::vector2("uv_scale", [1.0, 1.0]).with_group("uv"));
    let rotation = b.parameter(
        ParameterDecl::float("uv_rotation", 0.0)
            .with_group("uv")
            .with_hint(Hint::Angle),
    );
    let scroll = b.parameter(kit::vector2("uv_scroll", [0.0, 0.0]).with_group("uv"));
    let spin = b.parameter(ParameterDecl::float("uv_spin", 0.0).with_group("uv"));
    kit::value(
        b,
        "vector.uv_transform",
        "uv",
        [
            ("uv", plain.into()),
            ("offset", offset.into()),
            ("scale", scale.into()),
            ("rotation", rotation.into()),
            ("scroll", scroll.into()),
            ("spin", spin.into()),
            ("mask", mask.into()),
        ],
    )
}

pub(crate) struct Detail {
    pub(crate) rgb: Wire,
    pub(crate) alpha: Wire,
}

pub(crate) fn detail(b: &mut Builder<'_>) -> Detail {
    let texture = import::detail_texture(b);
    let second_uv = b.input(Input::SecondUv);
    let sampled = kit::sample_at(b, TextureKind::Colour, &texture, second_uv);
    let alpha = b.out(sampled, "a");
    let rgb = b.out(sampled, "rgb");
    let rgb = import::tinted(b, &rgb, import::DETAIL_TINT);
    Detail { rgb, alpha }
}

pub(crate) struct Sphere {
    pub(crate) factor: Wire,
    pub(crate) added: Wire,
    pub(crate) alpha: Wire,
}

pub(crate) fn sphere(b: &mut Builder<'_>, normal: &Wire) -> Sphere {
    let texture = import::sphere_texture(b);
    let mode = import::sphere_mode(b);
    let at = kit::value(
        b,
        "npr.matcap_uv",
        "uv",
        [
            ("normal", normal.into()),
            ("mode", MATCAP_VIEW_NORMAL.into()),
            ("flip", 1.0.into()),
        ],
    );
    let sampled = kit::sample_at(b, TextureKind::Colour, &texture, at);
    let color = b.out(sampled, "rgb");
    let color = import::tinted(b, &color, import::SPHERE_TINT);
    let opacity = b.out(sampled, "a");
    let chosen = |b: &mut Builder<'_>, wanted: import::SphereMode| {
        b.op(
            Op::Compare,
            [
                (&mode).into(),
                (wanted.index() as f32).into(),
                EQUAL_WITHIN.into(),
                EQUAL.into(),
            ],
        )
    };
    let adding = chosen(b, import::SphereMode::Add);
    let multiplying = chosen(b, import::SphereMode::Multiply);
    let bound = kit::value(b, "texture.bound", "value", [("texture", texture.into())]);
    let adding = b.multiply(adding, bound);
    let applied = b.add(&adding, &multiplying);
    Sphere {
        alpha: b.lerp(1.0, opacity, applied),
        factor: b.lerp([1.0, 1.0, 1.0], &color, multiplying),
        added: b.multiply(color, adding),
    }
}

pub(crate) struct Wet {
    pub(crate) lit: Wire,
    pub(crate) shade: Wire,
    film: Wire,
    normal: Wire,
    view: Wire,
    dry: Wire,
}

impl Wet {
    pub(crate) fn new(b: &mut Builder<'_>, lit: Wire, shade: Wire, normal: &Wire) -> Self {
        let porosity = import::porosity(b);
        let wet = kit::node(
            b,
            "npr.wet",
            [
                ("albedo", lit.into()),
                ("porosity", (&porosity).into()),
                ("normal", normal.into()),
            ],
        );
        let view = b.out(wet, "film_view");
        Self {
            lit: b.out(wet, "albedo"),
            film: b.out(wet, "film"),
            normal: b.out(wet, "film_normal"),
            dry: kit::one_minus(b, &view),
            view,
            shade: kit::value(
                b,
                "npr.wet",
                "albedo",
                [
                    ("albedo", shade.into()),
                    ("porosity", porosity.into()),
                    ("normal", normal.into()),
                ],
            ),
        }
    }

    pub(crate) fn glinting(
        &self,
        b: &mut Builder<'_>,
        direct: Wire,
        shadow: &Wire,
        irradiance: &Wire,
    ) -> Wire {
        let glint = kit::value(
            b,
            "npr.wet_glint",
            "value",
            [
                ("film_normal", (&self.normal).into()),
                ("film", (&self.film).into()),
            ],
        );
        let glint = b.multiply(glint, shadow);
        let glint = b.multiply(glint, irradiance);
        let direct = b.multiply(direct, &self.dry);
        b.add(direct, glint)
    }

    pub(crate) fn filmed(&self, b: &mut Builder<'_>, ambient: Wire, sky: &Wire) -> Wire {
        let film = kit::node(
            b,
            "npr.wet_film",
            [
                ("film_normal", (&self.normal).into()),
                ("film", (&self.film).into()),
            ],
        );
        let sheen = b.out(film, "sheen");
        let reflection = b.out(film, "reflection");
        let ambient = b.multiply(ambient, &self.dry);
        let sheen = b.multiply(sheen, sky);
        let reflection = b.multiply(reflection, &self.view);
        let ambient = b.add(ambient, sheen);
        b.add(ambient, reflection)
    }
}

pub(crate) fn unlit_line(b: &mut Builder<'_>, color: &Wire) -> Wire {
    let line = kit::emission(b, color);
    let opacity = import::outline_opacity(b);
    let clear = b.shader(NodeKind::Transparent, []);
    kit::mix_shader(b, &clear, &line, opacity)
}

pub(crate) fn outline_width_mode(b: &mut Builder<'_>) -> Wire {
    b.parameter(kit::options("outline_width_mode", &["world", "screen"], 0).with_group("outline"))
}
