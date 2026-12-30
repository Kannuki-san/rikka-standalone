use rikka_shader_graph::{
    Arg, Builder, Error, Graph, GraphKind, Input, Library, NodeKind, Op, ParameterDecl, Wire,
};
use rikka_slang::{Literal, ParameterKind, TextureKind};

use crate::import;
use crate::parts::{self, Wet};

const MMD_LIGHT: f32 = 154.0 / 255.0;
const MTOON_STEP: f32 = 2.0;
const SCREEN_WIDTH: f32 = 3.0;
const MMD_SHADE_SLOPE: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flavor {
    Mmd,
    Mtoon,
}

struct Draft<'b, 'l> {
    builder: &'b mut Builder<'l>,
}

impl Draft<'_, '_> {
    fn port<const N: usize>(&mut self, id: &str, inputs: [(&str, Arg); N], port: &str) -> Wire {
        let node = self.builder.external(id, inputs);
        self.builder.out(node, port)
    }

    fn sample(&mut self, kind: TextureKind, texture: &Wire, uv: &Wire, port: &str) -> Wire {
        let node = self
            .builder
            .texture(kind, [("texture", texture.into()), ("uv", uv.into())]);
        self.builder.out(node, port)
    }

    fn multiply(&mut self, a: impl Into<Arg>, b: impl Into<Arg>) -> Wire {
        self.builder.multiply(a, b)
    }

    fn add(&mut self, a: impl Into<Arg>, b: impl Into<Arg>) -> Wire {
        self.builder.add(a, b)
    }

    fn plus(&mut self, a: Wire, b: Option<&Wire>) -> Wire {
        match b {
            Some(b) => self.builder.add(a, b),
            None => a,
        }
    }

    fn one_minus(&mut self, value: &Wire) -> Wire {
        self.builder.op(Op::OneMinus, [value.into()])
    }

    fn parameter(&mut self, decl: ParameterDecl) -> Wire {
        self.builder.parameter(decl)
    }

    fn unit(&mut self, name: &str, default: f32, group: &str) -> Wire {
        self.parameter(
            ParameterDecl::float(name, default)
                .with_range(0.0, 1.0)
                .with_group(group),
        )
    }

    fn color(&mut self, name: &str, default: [f32; 3], group: &str) -> Wire {
        self.parameter(
            ParameterDecl::new(
                name,
                ParameterKind::Color {
                    alpha: false,
                    srgb: true,
                },
            )
            .with_default(Literal::Vec3(default))
            .with_group(group),
        )
    }

    fn texture(&mut self, name: &str, kind: TextureKind, group: &str) -> Wire {
        self.parameter(ParameterDecl::texture(name, kind).with_group(group))
    }
}

struct Rim {
    color: Wire,
    mix: Wire,
}

pub(crate) fn character(library: &Library, flavor: Flavor) -> Result<Graph, Error> {
    let mut builder = Builder::new(GraphKind::Material, library);
    let mut draft = Draft {
        builder: &mut builder,
    };
    shade(&mut draft, flavor);
    builder.finish()
}

fn mtoon_rim(d: &mut Draft<'_, '_>, normal: &Wire, uv: &Wire) -> Rim {
    let matcap_texture = d.texture("matcap_texture", TextureKind::Colour, "rim");
    let matcap_color = d.color("matcap_color", [1.0, 1.0, 1.0], "rim");
    let at = d.port("npr.matcap_uv", [("normal", normal.into())], "uv");
    let read = d.sample(TextureKind::Colour, &matcap_texture, &at, "rgb");
    let bound = d.port(
        "texture.bound",
        [("texture", matcap_texture.into())],
        "value",
    );
    let matcap = d.multiply(read, matcap_color);
    let matcap = d.multiply(matcap, bound);
    let rim_color = d.color("rim_color", [0.0, 0.0, 0.0], "rim");
    let power = d.parameter(
        ParameterDecl::float("rim_fresnel_power", 5.0)
            .with_soft_range(0.0, 100.0)
            .with_group("rim"),
    );
    let lift = d.unit("rim_lift", 0.0, "rim");
    let fresnel = d.port(
        "npr.fresnel_rim",
        [
            ("normal", normal.into()),
            ("power", power.into()),
            ("lift", lift.into()),
        ],
        "value",
    );
    let parametric = d.multiply(rim_color, fresnel);
    let rim = d.add(matcap, parametric);
    let rim_texture = d.texture("rim_texture", TextureKind::Colour, "rim");
    let painted = d.sample(TextureKind::Colour, &rim_texture, uv, "rgb");
    let color = d.multiply(rim, painted);
    let mix = d.unit("rim_lighting_mix", 1.0, "rim");
    Rim { color, mix }
}

fn shifted(d: &mut Draft<'_, '_>, facing: &Wire, uv: &Wire) -> Wire {
    let shift = d.parameter(
        ParameterDecl::float("shading_shift", 0.0)
            .with_soft_range(-1.0, 1.0)
            .with_group("shade"),
    );
    let texture = d.texture("shading_shift_texture", TextureKind::Data, "shade");
    let scale = d.parameter(ParameterDecl::float("shading_shift_scale", 1.0).with_group("shade"));
    let painted = d.sample(TextureKind::Data, &texture, uv, "rgba");
    let painted = d.builder.swizzle(painted, "x");
    let bound = d.port("texture.bound", [("texture", texture.into())], "value");
    let painted = d.multiply(painted, scale);
    let painted = d.multiply(painted, bound);
    let shift = d.add(shift, painted);
    d.add(facing, shift)
}

fn shade(d: &mut Draft<'_, '_>, flavor: Flavor) {
    let is_mmd = flavor == Flavor::Mmd;
    let uv = match flavor {
        Flavor::Mtoon => parts::animated_uv(d.builder),
        Flavor::Mmd => d.builder.input(Input::Uv),
    };

    let base_color = import::base_color(d.builder);
    let base_texture = import::base_texture(d.builder);
    let picture = d.builder.texture(
        TextureKind::Colour,
        [("texture", base_texture.into()), ("uv", (&uv).into())],
    );
    let picture_rgb = d.builder.out(picture, "rgb");
    let picture_rgb = match flavor {
        Flavor::Mmd => import::tinted(d.builder, &picture_rgb, import::BASE_TINT),
        Flavor::Mtoon => picture_rgb,
    };
    let picture_alpha = d.builder.out(picture, "a");
    let vertex = d.builder.input(Input::VertexColor);
    let vertex = d.builder.swizzle(vertex, "xyz");
    let color = d.builder.swizzle(&base_color, "xyz");
    let material = match flavor {
        Flavor::Mmd => {
            let ambient = import::ambient_color(d.builder);
            let lifted = d.add(color, ambient);
            d.builder.saturate(lifted)
        }
        Flavor::Mtoon => color,
    };
    let painted = d.multiply(&material, &picture_rgb);
    let mut albedo = d.multiply(&painted, &vertex);

    let reject = import::skin_reject(d.builder);
    let reject = d.port(
        "npr.skin_reject",
        [("color", painted.into()), ("amount", reject.into())],
        "value",
    );
    let opacity = d.builder.swizzle(&base_color, "w");
    let alpha = d.multiply(opacity, picture_alpha);
    let mut alpha = d.multiply(alpha, reject);

    let normal_texture = import::normal_texture(d.builder);
    let normal_scale = import::normal_scale(d.builder);
    let tangent_normal = d.sample(TextureKind::Normal, &normal_texture, &uv, "normal");
    let normal = d
        .builder
        .op(Op::NormalMap, [tangent_normal.into(), normal_scale.into()]);

    let shade_color = import::shade_color(d.builder);
    let shade_picture = match flavor {
        Flavor::Mtoon => {
            let shade_texture = d.texture("shade_texture", TextureKind::Colour, "shade");
            d.sample(TextureKind::Colour, &shade_texture, &uv, "rgb")
        }
        Flavor::Mmd => picture_rgb,
    };
    let shade_painted = d.multiply(shade_color, shade_picture);
    let mut shade = d.multiply(shade_painted, &vertex);

    let mut added = None;
    if is_mmd {
        let detail = parts::detail(d.builder);
        alpha = d.multiply(alpha, detail.alpha);
        albedo = d.multiply(albedo, &detail.rgb);
        shade = d.multiply(shade, detail.rgb);

        let sphere = parts::sphere(d.builder, &normal);
        alpha = d.multiply(alpha, sphere.alpha);
        albedo = d.multiply(albedo, &sphere.factor);
        shade = d.multiply(shade, sphere.factor);
        added = Some(sphere.added);
    }

    let rim = (!is_mmd).then(|| mtoon_rim(d, &normal, &uv));
    let rim_lit = rim.as_ref().map(|rim| d.multiply(&rim.color, &rim.mix));

    let wet = Wet::new(d.builder, albedo, shade, &normal);

    let light = d.builder.input(Input::LightDirection);
    let sample = d
        .builder
        .external("light.sample", [("normal", (&normal).into())]);
    let radiance = d.builder.out(sample, "color");
    let attenuation = d.builder.out(sample, "attenuation");
    let shadowing = d.builder.external("light.shadow", []);
    let shadow = d.builder.out(shadowing, "map");
    let tint = d.builder.out(shadowing, "filter");
    let scale = d.port("npr.light_scale", [], "value");
    let falloff = d.multiply(attenuation, scale);
    let tinted = d.multiply(radiance, tint);
    let irradiance = d.multiply(tinted, falloff);
    let facing = d.builder.dot(&normal, &light);

    let value = match flavor {
        Flavor::Mtoon => shifted(d, &facing, &uv),
        Flavor::Mmd => facing.clone(),
    };
    let toony = d.unit(
        "shading_toony",
        match flavor {
            Flavor::Mmd => 0.95,
            Flavor::Mtoon => 0.9,
        },
        "shade",
    );
    let step = d.port(
        "npr.toon_step",
        [
            ("value", value.into()),
            ("edge", 0.0.into()),
            ("mode", MTOON_STEP.into()),
            ("toony", toony.into()),
        ],
        "value",
    );
    let shading = d.multiply(step, &shadow);
    let full = d.plus(wet.lit.clone(), added.as_ref().or(rim_lit.as_ref()));
    let cel = d.builder.lerp(&wet.shade, &wet.lit, &shading);
    let cel = d.plus(cel, added.as_ref());
    let unramped = match &rim_lit {
        Some(rim) => {
            let lifted = d.multiply(rim, &shading);
            d.add(cel, lifted)
        }
        None => cel,
    };
    let toned = match flavor {
        Flavor::Mmd => ramped(d, &full, unramped, &facing, &shadow),
        Flavor::Mtoon => unramped,
    };
    let mut direct = d.multiply(&irradiance, toned);

    if is_mmd {
        let specular_color = import::specular_color(d.builder);
        let power = import::specular_power(d.builder);
        let term = d.port(
            "npr.stepped_specular",
            [
                ("normal", (&normal).into()),
                ("light", (&light).into()),
                ("shininess", power.into()),
            ],
            "term",
        );
        let reflect = d.multiply(specular_color, MMD_LIGHT);
        let highlight = d.multiply(reflect, term);
        let highlight = d.multiply(highlight, &shadow);
        let highlight = d.multiply(highlight, &irradiance);
        direct = d.add(direct, highlight);
    }
    let direct = wet.glinting(d.builder, direct, &shadow, &irradiance);

    let sky = match flavor {
        Flavor::Mtoon => {
            let equalization = d.unit("gi_equalization", 0.9, "shade");
            d.port(
                "light.environment",
                [
                    ("normal", (&normal).into()),
                    ("equalization", equalization.into()),
                ],
                "equalized",
            )
        }
        Flavor::Mmd => d.port("light.indirect", [("normal", (&normal).into())], "sky"),
    };
    let mut ambient = d.multiply(&sky, &full);
    if let Some(rim) = &rim {
        let unlit = d.one_minus(&rim.mix);
        let constant = d.multiply(&rim.color, unlit);
        ambient = d.add(ambient, constant);
    }
    let ambient = wet.filmed(d.builder, ambient, &sky);

    let lighting = d.builder.shader(
        NodeKind::Lighting,
        [("light", (&direct).into()), ("ambient", (&ambient).into())],
    );
    let emission_color = import::emission_color(d.builder);
    let emission_texture = import::emission_texture(d.builder);
    let glow = d.sample(TextureKind::Colour, &emission_texture, &uv, "rgb");
    let glow = d.multiply(emission_color, glow);
    let glow = d
        .builder
        .shader(NodeKind::Emission, [("color", glow.into())]);
    let surface = d.builder.shader(
        NodeKind::AddShader,
        [("a", lighting.into()), ("b", glow.into())],
    );

    let outline_color = import::outline_color(d.builder);
    let outline = match flavor {
        Flavor::Mtoon => {
            let mix = d.unit("outline_lighting_mix", 1.0, "outline");
            let tinted = d.multiply(&outline_color, &mix);
            let light = d.multiply(&tinted, &direct);
            let shaded = d.multiply(&tinted, &ambient);
            let unlit = d.one_minus(&mix);
            let flat = d.multiply(&outline_color, unlit);
            let ambient = d.add(shaded, flat);
            d.builder.shader(
                NodeKind::Lighting,
                [("light", light.into()), ("ambient", ambient.into())],
            )
        }
        Flavor::Mmd => parts::unlit_line(d.builder, &outline_color),
    };
    let width = import::outline_width(d.builder);
    let (width, mode): (Wire, Arg) = match flavor {
        Flavor::Mtoon => {
            let width_texture = d.texture("outline_width_texture", TextureKind::Data, "outline");
            let painted = d.sample(TextureKind::Data, &width_texture, &uv, "rgba");
            let painted = d.builder.swizzle(painted, "y");
            let mode = parts::outline_width_mode(d.builder);
            (
                d.multiply(width, painted),
                d.multiply(mode, SCREEN_WIDTH).into(),
            )
        }
        Flavor::Mmd => (width, SCREEN_WIDTH.into()),
    };
    let width = d.port(
        "npr.outline_width",
        [("width", width.into()), ("mode", mode)],
        "value",
    );
    d.builder.output([
        ("surface", surface.into()),
        ("alpha", alpha.into()),
        ("outline", outline.into()),
        ("outline_width", width.into()),
    ]);
}

fn ramped(
    d: &mut Draft<'_, '_>,
    full: &Wire,
    unramped: Wire,
    facing: &Wire,
    shadow: &Wire,
) -> Wire {
    let texture = import::toon_texture(d.builder);
    let bound = d.port("texture.bound", [("texture", (&texture).into())], "value");
    let ramp = d.port(
        "npr.vertical_ramp",
        [("texture", (&texture).into()), ("facing", facing.into())],
        "color",
    );
    let bottom = d.port(
        "npr.vertical_ramp",
        [("texture", texture.into()), ("facing", (-1.0).into())],
        "color",
    );
    let tone = d.builder.lerp(bottom, ramp, shadow);
    let facing_light = d.multiply(facing, MMD_SHADE_SLOPE);
    let facing_light = d.builder.saturate(facing_light);
    let bright = d
        .builder
        .op(Op::Minimum, [facing_light.into(), shadow.into()]);
    let dark = d.one_minus(&bright);
    let retoned = import::tinted(d.builder, &tone, import::TOON_TINT);
    let change = d.builder.subtract(retoned, &tone);
    let change = d.multiply(change, dark);
    let tone = d.add(tone, &change);
    let ramped = d.multiply(full, tone);
    let changed = d.multiply(full, change);
    let unramped = d.add(unramped, changed);
    d.builder
        .op(Op::Switch, [unramped.into(), ramped.into(), bound.into()])
}
