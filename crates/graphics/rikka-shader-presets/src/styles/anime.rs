use rikka_shader_graph::{
    Builder, Error, Graph, GraphKind, Input, Library, NodeId, Op, ParameterDecl, Wire,
};
use rikka_slang::{Literal, Role, TextureKind};

use crate::import::{self, Class, classed};
use crate::kit;
use crate::parts::{self, Wet};
use crate::{Family, Preset};

const DISTANCE_WIDTH: f32 = 2.0;
const SCREEN_WIDTH: f32 = 3.0;
const DEPTH_SCALING: f32 = 1.0;
const COLORFUL_SHARE: f32 = 0.85;
const COLORFUL_SHADE: f32 = 0.92;

const FLESH: &[Class] = &[Class::Skin, Class::Face, Class::Blush];
const FACIAL: &[Class] = &[Class::Face, Class::Mouth, Class::Blush];
const PAINTED: &[Class] = &[Class::Eye, Class::Lash];

pub(super) fn presets() -> Vec<Preset> {
    vec![Preset {
        key: "anime",
        title: "Anime game",
        summary: "Current anime-game character shading without authored maps: soft-edged two-tone light with shade colors derived from the paint, a red terminator on skin, a head-plane face shadow, hair shadow on the face, an angel ring, a studio reflection on metals, a light-side depth rim and thin outlines in the color of what they bound.",
        family: Family::Stylized,
        build: anime,
    }]
}

fn tints(
    name: &str,
    group: &str,
    rest: [f32; 3],
    classes: &[(&[Class], [f32; 3])],
) -> ParameterDecl {
    let mut decl = kit::color(name, rest).with_group(group);
    decl.presets = classed(classes, Literal::Vec3);
    decl
}

fn share(name: &str, group: &str, rest: f32, classes: &[(&[Class], f32)]) -> ParameterDecl {
    let mut decl = kit::unit(name, rest).with_group(group);
    decl.presets = classed(classes, Literal::Float);
    decl
}

struct Paint {
    lit: Wire,
    shade: Wire,
    added: Wire,
    alpha: Wire,
    normal: Wire,
    uv: Wire,
}

fn saturated(b: &mut Builder<'_>, color: &Wire) -> Wire {
    let brightest = b.op(Op::ComponentMax, [color.into()]);
    let brightest = kit::maximum(b, brightest, 1e-3);
    kit::divide(b, color, brightest)
}

fn paint(b: &mut Builder<'_>) -> Paint {
    let uv = b.frame("UV", |b| parts::animated_uv(b));
    let (painted, vertex, alpha) = b.frame("Paint", |b| {
        let base_color = import::base_color(b);
        let ambient = import::ambient_color(b);
        let texture = import::base_texture(b);
        let picture = kit::sample_at(b, TextureKind::Colour, &texture, &uv);
        let rgb = b.out(picture, "rgb");
        let rgb = import::tinted(b, &rgb, import::BASE_TINT);
        let color = kit::channel(b, &base_color, "xyz");
        let color = b.add(color, ambient);
        let color = b.saturate(color);
        let painted = b.multiply(color, rgb);
        let vertex = b.input(Input::VertexColor);
        let vertex = kit::channel(b, &vertex, "xyz");
        let reject = import::skin_reject(b);
        let reject = kit::value(
            b,
            "npr.skin_reject",
            "value",
            [("color", (&painted).into()), ("amount", reject.into())],
        );
        let opacity = kit::channel(b, &base_color, "w");
        let texel = b.out(picture, "a");
        let alpha = b.multiply(opacity, texel);
        (painted, vertex, b.multiply(alpha, reject))
    });
    let normal = b.frame("Normal map", |b| {
        let texture = import::normal_texture(b);
        let scale = import::normal_scale(b);
        let texel = kit::sample_at(b, TextureKind::Normal, &texture, &uv);
        let tangent = b.out(texel, "normal");
        b.op(Op::NormalMap, [tangent.into(), scale.into()])
    });
    let (factor, added, alpha) = b.frame("Sphere, matcap and second texture", |b| {
        let detail = parts::detail(b);
        let sphere = parts::sphere(b, &normal);
        let alpha = b.multiply(alpha, detail.alpha);
        let alpha = b.multiply(alpha, sphere.alpha);
        let factor = b.multiply(detail.rgb, sphere.factor);
        let factor = b.multiply(factor, vertex);
        let matcap =
            b.parameter(kit::texture("matcap_texture", TextureKind::Colour).with_group("sphere"));
        let tint = b.parameter(kit::color("matcap_color", [1.0, 1.0, 1.0]).with_group("sphere"));
        let at = kit::value(b, "npr.matcap_uv", "uv", [("normal", (&normal).into())]);
        let bound = kit::value(b, "texture.bound", "value", [("texture", (&matcap).into())]);
        let read = kit::sample_at(b, TextureKind::Colour, &matcap, at);
        let read = b.out(read, "rgb");
        let read = b.multiply(read, tint);
        let read = b.multiply(read, bound);
        (factor, b.add(sphere.added, read), alpha)
    });
    let lit = b.multiply(painted, &factor);
    let shade = shade_paint(b, &lit, &factor, &uv);
    Paint {
        lit,
        shade,
        added,
        alpha,
        normal,
        uv,
    }
}

fn shade_paint(b: &mut Builder<'_>, lit: &Wire, factor: &Wire, uv: &Wire) -> Wire {
    b.frame("Shade color", |b| {
        let tint = b.parameter(
            tints(
                "shade_tint",
                "shade",
                [0.62, 0.61, 0.78],
                &[
                    (FLESH, [0.92, 0.69, 0.67]),
                    (&[Class::Hair], [0.62, 0.57, 0.76]),
                    (&[Class::Mouth], [0.85, 0.6, 0.58]),
                    (&[Class::Eye], [0.74, 0.74, 0.88]),
                    (&[Class::Lash], [0.8, 0.7, 0.72]),
                    (&[Class::Stocking], [0.62, 0.52, 0.62]),
                ],
            )
            .with_label("Shade tint"),
        );
        let depth = b.parameter(
            share("shade_saturation", "shade", 0.4, &[(FLESH, 0.5)]).with_label("Deepen the hue"),
        );
        let hue = saturated(b, lit);
        let deepened = b.lerp([1.0, 1.0, 1.0], &hue, depth);
        let derived = b.multiply(lit, deepened);
        let neutral = b.op(Op::ComponentMin, [(&hue).into()]);
        let colorful = kit::one_minus(b, neutral);
        let colorful = b.multiply(colorful, COLORFUL_SHARE);
        let plain = b.op(Op::ComponentMax, [(&tint).into()]);
        let plain = b.multiply(plain, COLORFUL_SHADE);
        let tint = b.lerp(tint, plain, colorful);
        let derived = b.multiply(derived, tint);

        let authored_color = import::shade_color(b);
        let texture =
            b.parameter(kit::texture("shade_texture", TextureKind::Colour).with_group("shade"));
        let picture = kit::sample_at(b, TextureKind::Colour, &texture, uv);
        let picture = b.out(picture, "rgb");
        let authored = b.multiply(authored_color, picture);
        let authored = b.multiply(authored, factor);
        let share = b.parameter(
            kit::unit("shade_authored", 0.0)
                .with_group("shade")
                .with_label("Use the model's own shade color"),
        );
        b.lerp(derived, authored, share)
    })
}

struct Gear {
    metalness: Wire,
    roughness: Wire,
    occlusion: Wire,
}

fn gear(b: &mut Builder<'_>, uv: &Wire) -> Gear {
    b.frame("Metal, roughness and occlusion", |b| {
        let texture = b.parameter(
            kit::texture("metal_roughness_texture", TextureKind::Data).with_group("material"),
        );
        let texel = kit::sample_at(b, TextureKind::Data, &texture, uv);
        let texel = b.out(texel, "rgba");
        let metalness = b.parameter(
            kit::unit("base_metalness", 0.0)
                .with_group("material")
                .with_label("Metalness")
                .with_role(Role::Metalness),
        );
        let roughness = b.parameter(
            kit::unit("specular_roughness", 0.5)
                .with_group("material")
                .with_label("Roughness"),
        );
        let strength = b.parameter(
            kit::unit("occlusion_strength", 0.0)
                .with_group("material")
                .with_label("Painted occlusion"),
        );
        let blue = kit::channel(b, &texel, "z");
        let green = kit::channel(b, &texel, "y");
        let red = kit::channel(b, &texel, "x");
        Gear {
            metalness: b.multiply(metalness, blue),
            roughness: b.multiply(roughness, green),
            occlusion: b.lerp(1.0, red, strength),
        }
    })
}

struct Light {
    irradiance: Wire,
    facing: Wire,
    band: Wire,
    deep: Wire,
    form: Wire,
    terminator: Wire,
    caught: Wire,
}

fn light(b: &mut Builder<'_>, normal: &Wire, occlusion: &Wire) -> Light {
    let (irradiance, map) = b.frame("Incoming light", |b| {
        let sample = kit::node(b, "light.sample", [("normal", normal.into())]);
        let radiance = b.out(sample, "color");
        let attenuation = b.out(sample, "attenuation");
        let shadow = kit::node(b, "light.shadow", []);
        let map = b.out(shadow, "map");
        let filter = b.out(shadow, "filter");
        let scale = kit::value(b, "npr.light_scale", "value", []);
        let falloff = b.multiply(attenuation, scale);
        let tinted = b.multiply(radiance, filter);
        (b.multiply(tinted, falloff), map)
    });
    let facing = b.frame("Face shadow", |b| {
        let toward = b.input(Input::LightDirection);
        let facing = b.dot(normal, toward);
        let share = b.parameter(
            share("face_shadow", "face", 0.0, &[(FACIAL, 1.0)]).with_label("Head-plane shadow"),
        );
        let nose = b.parameter(kit::unit("nose_shadow", 0.6).with_group("face"));
        let face = kit::value(
            b,
            "npr.face_procedural",
            "value",
            [("nose_shadow", nose.into())],
        );
        b.lerp(facing, face, share)
    });
    let caught = b.frame("Cast shadows", |b| {
        let cast = b.parameter(
            share(
                "cast_shadow",
                "shade",
                1.0,
                &[(FACIAL, 0.0), (PAINTED, 0.0)],
            )
            .with_label("Receive shadows"),
        );
        let cast = b.lerp(1.0, map, cast);
        let amount = b.parameter(
            share("hair_shadow", "face", 0.0, &[(FACIAL, 1.0), (PAINTED, 0.6)])
                .with_label("Hair shadow"),
        );
        let distance = b.parameter(
            kit::amount("hair_shadow_distance", 0.018, 0.0, 0.1)
                .with_group("face")
                .with_label("Hair shadow length"),
        );
        let reach = b.parameter(
            kit::amount("hair_shadow_reach", 0.15, 0.0, 1.0)
                .with_group("face")
                .with_label("Hair shadow depth"),
        );
        let hair = kit::value(
            b,
            "npr.hair_shadow",
            "lit",
            [
                ("distance", distance.into()),
                ("reach", reach.into()),
                ("softness", 0.35.into()),
            ],
        );
        let hair = b.lerp(1.0, hair, amount);
        b.multiply(cast, hair)
    });
    b.frame("Two tones", |b| {
        let edge = b.parameter(
            share(
                "shade_edge",
                "shade",
                0.5,
                &[(FLESH, 0.47), (&[Class::Hair], 0.48)],
            )
            .with_label("Shade position"),
        );
        let softness = b.parameter(
            share(
                "shade_softness",
                "shade",
                0.1,
                &[
                    (&[Class::Skin, Class::Stocking], 0.16),
                    (FACIAL, 0.06),
                    (&[Class::Hair], 0.08),
                ],
            )
            .with_label("Shade softness"),
        );
        let flatness = b.parameter(
            share(
                "flatness",
                "shade",
                0.0,
                &[(PAINTED, 0.6), (&[Class::Mouth], 0.4)],
            )
            .with_label("Keep the paint"),
        );
        let half = b.multiply(&facing, 0.5);
        let half = b.add(half, 0.5);
        let value = b.multiply(&half, occlusion);
        let value = b.multiply(value, &caught);
        let band = kit::value(
            b,
            "npr.toon_step",
            "value",
            [
                ("value", (&value).into()),
                ("edge", (&edge).into()),
                ("feather", softness.into()),
            ],
        );
        let band = b.lerp(band, 1.0, &flatness);
        let deep = kit::value(
            b,
            "npr.toon_step",
            "value",
            [
                ("value", (&half).into()),
                ("edge", 0.2.into()),
                ("feather", 0.2.into()),
            ],
        );
        let deep = b.lerp(deep, 1.0, &flatness);
        let form = b.smoothstep(0.5, 0.95, half);
        let form = b.lerp(form, 1.0, flatness);
        let width = b.parameter(
            kit::amount("terminator_width", 0.14, 0.01, 0.5)
                .with_group("shade")
                .with_label("Terminator width"),
        );
        let offset = b.subtract(value, edge);
        let away = b.op(Op::Absolute, [offset.into()]);
        let width = kit::maximum(b, width, 1e-3);
        let near = kit::divide(b, away, width);
        let near = kit::one_minus(b, near);
        let terminator = b.saturate(near);
        Light {
            irradiance,
            facing,
            band,
            deep,
            form,
            terminator,
            caught,
        }
    })
}

fn toned(b: &mut Builder<'_>, wet: &Wet, light: &Light, added: &Wire) -> Wire {
    b.frame("Tone", |b| {
        let deep_tint = b.parameter(
            tints(
                "deep_tint",
                "shade",
                [0.78, 0.76, 0.88],
                &[(FLESH, [0.92, 0.78, 0.76])],
            )
            .with_label("Deep shade"),
        );
        let deep = b.lerp(deep_tint, [1.0, 1.0, 1.0], &light.deep);
        let shade = b.multiply(&wet.shade, deep);
        let form_tint = b.parameter(
            tints(
                "form_tint",
                "shade",
                [0.89, 0.88, 0.93],
                &[(FLESH, [0.98, 0.9, 0.89])],
            )
            .with_label("Soft form shading"),
        );
        let form = b.lerp(form_tint, [1.0, 1.0, 1.0], &light.form);
        let lit = b.multiply(&wet.lit, form);
        let tone = b.lerp(shade, lit, &light.band);
        let color = b.parameter(
            tints(
                "terminator_color",
                "shade",
                [0.9, 0.78, 0.82],
                &[(FLESH, [1.0, 0.56, 0.48])],
            )
            .with_label("Terminator color"),
        );
        let strength = b.parameter(
            share(
                "terminator_strength",
                "shade",
                0.0,
                &[
                    (&[Class::Skin], 0.45),
                    (FACIAL, 0.35),
                    (&[Class::Stocking], 0.2),
                ],
            )
            .with_label("Terminator strength"),
        );
        let warm = b.multiply(&wet.lit, color);
        let warmth = b.multiply(&light.terminator, strength);
        let tone = b.lerp(tone, warm, warmth);
        let kept = b.lerp(0.4, 1.0, &light.band);
        let added = b.multiply(added, kept);
        b.add(tone, added)
    })
}

fn metallic(b: &mut Builder<'_>, lit: &Wire, normal: &Wire, gear: &Gear, band: &Wire) -> Wire {
    b.frame("Studio reflection", |b| {
        let seen = kit::value(
            b,
            "vector.view_transform",
            "value",
            [("vector", normal.into())],
        );
        let across = kit::channel(b, &seen, "x");
        let up = kit::channel(b, &seen, "y");
        let across = b.multiply(across, 0.3);
        let height = b.add(up, across);
        let sky = b.smoothstep(0.1, 0.65, &height);
        let below = b.op(Op::Negate, [(&height).into()]);
        let ground = b.smoothstep(0.25, 0.8, below);
        let horizon = b.op(Op::Absolute, [height.into()]);
        let horizon = b.smoothstep(0.0, 0.3, horizon);
        let horizon = kit::one_minus(b, horizon);
        let sky = b.multiply(sky, 0.6);
        let ground = b.multiply(ground, 0.25);
        let horizon = b.multiply(horizon, 0.3);
        let value = b.add(sky, ground);
        let value = b.add(value, 0.4);
        let value = b.subtract(value, horizon);
        let blur = b.multiply(&gear.roughness, 0.8);
        let value = b.lerp(value, 0.62, blur);
        let glint = kit::value(
            b,
            "npr.stepped_specular",
            "term",
            [("normal", normal.into()), ("shininess", 80.0.into())],
        );
        let in_shade = kit::one_minus(b, band);
        kit::value(
            b,
            "npr.metal",
            "value",
            [
                ("albedo", lit.into()),
                ("value", value.into()),
                ("dark", [0.24, 0.2, 0.26].into()),
                ("light", [1.3, 1.28, 1.25].into()),
                ("term", glint.into()),
                ("sharp_edge", 0.85.into()),
                ("intensity", 0.6.into()),
                ("shadow", in_shade.into()),
                ("shadow_color", [0.66, 0.63, 0.76].into()),
            ],
        )
    })
}

fn gloss(b: &mut Builder<'_>, lit: &Wire, normal: &Wire, band: &Wire) -> Wire {
    b.frame("Soft highlight", |b| {
        let strength = b.parameter(
            share(
                "highlight_strength",
                "highlight",
                0.06,
                &[
                    (&[Class::Skin], 0.08),
                    (&[Class::Stocking], 0.22),
                    (&[Class::Mouth], 0.15),
                    (
                        &[
                            Class::Face,
                            Class::Blush,
                            Class::Hair,
                            Class::Eye,
                            Class::Lash,
                        ],
                        0.0,
                    ),
                ],
            )
            .with_label("Highlight"),
        );
        let shine = kit::value(
            b,
            "npr.stepped_specular",
            "revealed",
            [
                ("normal", normal.into()),
                ("shininess", 32.0.into()),
                ("threshold", 0.4.into()),
                ("softness", 0.25.into()),
            ],
        );
        let shine = b.multiply(shine, band);
        let shine = b.multiply(shine, strength);
        let color = b.lerp(lit, [1.0, 1.0, 1.0], 0.4);
        b.multiply(color, shine)
    })
}

fn angel_ring(b: &mut Builder<'_>, head: NodeId, lit: &Wire, normal: &Wire, band: &Wire) -> Wire {
    b.frame("Angel ring", |b| {
        let group = "hair";
        let strength = b.parameter(
            share("ring_strength", group, 0.0, &[(&[Class::Hair], 0.45)])
                .with_label("Ring strength"),
        );
        let height = b.parameter(
            kit::amount("ring_height", 0.5, 0.0, 1.5)
                .with_group(group)
                .with_label("Ring height"),
        );
        let jag = b.parameter(
            kit::amount("ring_jag", 0.35, 0.0, 1.0)
                .with_group(group)
                .with_label("Ring jaggedness"),
        );
        let center = b.out(head, "center");
        let radius = b.out(head, "radius");
        let up = b.out(head, "up");
        let right = b.out(head, "right");
        let forward = b.out(head, "forward");
        let present = b.out(head, "present");
        let position = kit::position(b);
        let offset = b.subtract(position, center);
        let side = b.dot(&offset, right);
        let front = b.dot(&offset, forward);
        let around = b.op(Op::ArcTangent2, [side.into(), front.into()]);
        let across = kit::combine(b, [around.into(), 0.0.into(), 0.0.into()]);
        let coarse = b.op(Op::GradientNoise, [(&across).into(), 7.0.into()]);
        let fine = b.op(Op::GradientNoise, [across.into(), 23.0.into()]);
        let noise = b.lerp(coarse, fine, 0.35);
        let noise = b.subtract(noise, 0.5);
        let shift = b.multiply(noise, jag);
        let shift = b.add(shift, height);
        let bent = kit::value(
            b,
            "npr.sphere_band",
            "normal",
            [("normal", normal.into()), ("falloff", 8.0.into())],
        );
        let bent = b.lerp(normal, bent, 0.65);
        let bent = kit::normalize(b, bent);
        let lobe = kit::value(
            b,
            "npr.kajiya_kay",
            "primary",
            [
                ("tangent", up.into()),
                ("normal", bent.into()),
                ("shift", shift.into()),
                ("exponent", 90.0.into()),
                ("strength", 1.0.into()),
            ],
        );
        let ring = b.smoothstep(0.45, 0.8, lobe);
        let away = b.op(Op::Length, [offset.into()]);
        let away = kit::divide(b, away, radius);
        let far = b.smoothstep(1.7, 2.6, away);
        let near = kit::one_minus(b, far);
        let ring = b.multiply(ring, near);
        let ring = b.multiply(ring, present);
        let kept = b.lerp(0.25, 1.0, band);
        let ring = b.multiply(ring, kept);
        let ring = b.multiply(ring, strength);
        let color = b.lerp(lit, [1.0, 1.0, 1.0], 0.3);
        b.multiply(color, ring)
    })
}

fn rim(b: &mut Builder<'_>, head: NodeId, lit: &Wire, normal: &Wire, light: &Light) -> Wire {
    b.frame("Light-side depth rim", |b| {
        let group = "rim";
        let strength = b.parameter(
            share(
                "rim_strength",
                group,
                0.4,
                &[
                    (&[Class::Face, Class::Blush], 0.2),
                    (&[Class::Eye, Class::Lash, Class::Mouth], 0.0),
                ],
            )
            .with_label("Rim strength"),
        );
        let width = b.parameter(
            kit::amount("rim_width", 5.0, 0.0, 16.0)
                .with_group(group)
                .with_label("Rim width"),
        );
        let scale = b.out(head, "scale");
        let mask = kit::value(
            b,
            "npr.depth_rim",
            "mask",
            [
                ("normal", normal.into()),
                ("width", width.into()),
                ("scaling", DEPTH_SCALING.into()),
                ("low", 0.03.into()),
                ("high", 0.1.into()),
                ("scale", scale.into()),
            ],
        );
        let side = kit::value(
            b,
            "npr.light_side",
            "value",
            [
                ("facing", (&light.facing).into()),
                ("low", (-0.1).into()),
                ("high", 0.5.into()),
            ],
        );
        let open = b.lerp(0.3, 1.0, &light.caught);
        let rim = b.multiply(mask, side);
        let rim = b.multiply(rim, open);
        let rim = b.multiply(rim, strength);
        let color = b.lerp(lit, [1.0, 1.0, 1.0], 0.35);
        b.multiply(color, rim)
    })
}

fn surroundings(
    b: &mut Builder<'_>,
    wet: &Wet,
    normal: &Wire,
    added: &Wire,
    occlusion: &Wire,
) -> Wire {
    b.frame("Ambient", |b| {
        let equalization = b.parameter(
            kit::unit("gi_equalization", 0.8)
                .with_group("shade")
                .with_label("Even ambient"),
        );
        let sky = kit::value(
            b,
            "light.environment",
            "equalized",
            [
                ("normal", normal.into()),
                ("equalization", equalization.into()),
            ],
        );
        let screen = kit::value(
            b,
            "light.indirect",
            "occlusion",
            [("normal", normal.into())],
        );
        let open = b.multiply(screen, occlusion);
        let paint = b.lerp(&wet.shade, &wet.lit, open);
        let added = b.multiply(added, 0.5);
        let paint = b.add(paint, added);
        let ambient = b.multiply(&sky, paint);
        wet.filmed(b, ambient, &sky)
    })
}

struct Line {
    shader: Wire,
    width: Wire,
}

fn line(b: &mut Builder<'_>, head: NodeId, paint: &Wire, uv: &Wire) -> Line {
    b.frame("Outline", |b| {
        let group = "outline";
        let depth = b.parameter(
            share(
                "outline_depth",
                group,
                0.16,
                &[(FLESH, 0.3), (&[Class::Hair], 0.22)],
            )
            .with_label("Line brightness"),
        );
        let hue = saturated(b, paint);
        let hue = b.multiply(&hue, &hue);
        let derived = b.multiply(paint, hue);
        let derived = b.multiply(derived, depth);
        let derived = b.multiply(derived, [0.95, 0.82, 1.0]);
        let authored = import::outline_color(b);
        let share = b.parameter(
            kit::unit("outline_authored", 0.0)
                .with_group(group)
                .with_label("Use the model's own line color"),
        );
        let color = b.lerp(derived, authored, share);

        let width = import::outline_width(b);
        let texture =
            b.parameter(kit::texture("outline_width_texture", TextureKind::Data).with_group(group));
        let painted = kit::sample_at(b, TextureKind::Data, &texture, uv);
        let painted = b.out(painted, "rgba");
        let painted = kit::channel(b, &painted, "y");
        let width = b.multiply(width, painted);
        let mode = parts::outline_width_mode(b);
        let mode = b.lerp(DISTANCE_WIDTH, SCREEN_WIDTH, mode);
        let scale = b.out(head, "scale");
        let width = kit::value(
            b,
            "npr.outline_width",
            "value",
            [
                ("width", width.into()),
                ("mode", mode.into()),
                ("scale", scale.into()),
                ("min_pixels", 0.75.into()),
                ("max_pixels", 3.5.into()),
            ],
        );
        Line {
            shader: parts::unlit_line(b, &color),
            width,
        }
    })
}

fn anime(library: &Library) -> Result<Graph, Error> {
    let mut builder = Builder::new(GraphKind::Material, library);
    let b = &mut builder;
    let paint = paint(b);
    let gear = gear(b, &paint.uv);
    let wet = b.frame("Wetness", |b| {
        Wet::new(b, paint.lit.clone(), paint.shade, &paint.normal)
    });
    let light = light(b, &paint.normal, &gear.occlusion);
    let tone = toned(b, &wet, &light, &paint.added);
    let metal = metallic(b, &wet.lit, &paint.normal, &gear, &light.band);
    let tone = b.lerp(tone, metal, &gear.metalness);
    let gloss = gloss(b, &wet.lit, &paint.normal, &light.band);
    let head = kit::node(b, "npr.head", []);
    let ring = angel_ring(b, head, &wet.lit, &paint.normal, &light.band);
    let rim = rim(b, head, &wet.lit, &paint.normal, &light);
    let bright = b.add(gloss, ring);
    let bright = b.add(bright, rim);
    let tone = b.add(tone, bright);
    let direct = b.multiply(tone, &light.irradiance);
    let direct = wet.glinting(b, direct, &light.caught, &light.irradiance);
    let ambient = surroundings(b, &wet, &paint.normal, &paint.added, &gear.occlusion);
    let shaded = kit::lighting(b, &direct, &ambient);
    let glow = b.frame("Emission", |b| {
        let color = import::emission_color(b);
        let texture = import::emission_texture(b);
        let texel = kit::sample_at(b, TextureKind::Colour, &texture, &paint.uv);
        let texel = b.out(texel, "rgb");
        let glow = b.multiply(color, texel);
        kit::emission(b, glow)
    });
    let surface = kit::add_shader(b, &shaded, &glow);
    let line = line(b, head, &paint.lit, &paint.uv);
    b.output([
        ("surface", surface.into()),
        ("alpha", paint.alpha.into()),
        ("outline", line.shader.into()),
        ("outline_width", line.width.into()),
    ]);
    builder.finish()
}
