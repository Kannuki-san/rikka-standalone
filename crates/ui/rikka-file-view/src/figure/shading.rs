use std::f32::consts::PI;

use rikka_model::glam::{Quat, Vec3};
use rikka_model::humanoid::Anatomy;
use rikka_model::{HumanBone, Instance, Model, Shading};
use rikka_model_gpu::{HeadRest, ModelLook};
use rikka_renderer_3d::{
    Composite, CompositeInput, Environment, Figure, FigureId, Fog, Frame, Glow, Head, Illumination,
    Light, Look, Occlusion, Operation, Reflections, ScreenShadows, ShadowQuality, Shadows, Tier,
    Tone, ToneMapping, Tonemap,
};

use crate::figure::orbit::Orbit;

const AMBIENT: f32 = 0.25;
const KEY: f32 = 3.0;
const FILL: f32 = 0.8;

const PLAIN_AMBIENT: f32 = 0.1;
const PLAIN_KEY: f32 = 0.9;

const TOON_AMBIENT: f32 = 0.27;
const TOON_KEY: f32 = 0.71 * PI;
const TOON_LIGHT: Vec3 = Vec3::new(0.68, 0.66, 0.62);
const TOON_PENUMBRA: f32 = 0.01;
const OCCLUSION_REACH: f32 = 0.08;
const BLOOM: f32 = 0.35;
const BLOOM_THRESHOLD: f32 = 0.95;

pub(crate) const LOOKS: [ModelLook; 2] = [ModelLook::Anime, ModelLook::Imported];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Character {
    pub(crate) fitting: ModelLook,
    head: Option<HeadRest>,
    is_toon: bool,
}

impl Character {
    pub(crate) fn of(model: &Model) -> Self {
        let anatomy = Anatomy::recognize(model);
        let is_figure = [
            HumanBone::Hips,
            HumanBone::Head,
            HumanBone::LeftUpperLeg,
            HumanBone::RightUpperLeg,
        ]
        .into_iter()
        .all(|bone| anatomy.node(bone).is_some());
        let is_toon = model
            .materials
            .iter()
            .any(|material| matches!(material.shading, Shading::Toon(_)));
        Self {
            fitting: match is_figure || is_toon {
                true => ModelLook::Anime,
                false => ModelLook::Imported,
            },
            head: HeadRest::new(model, &anatomy),
            is_toon,
        }
    }

    pub(crate) fn light(
        &self,
        frame: &mut Frame,
        look: ModelLook,
        shown: &Instance,
        orbit: &Orbit,
    ) -> Option<FigureId> {
        match look {
            ModelLook::Anime => {
                let head = self.head.map(|head| head.place(shown));
                Some(light_anime(frame, head, orbit))
            }
            ModelLook::Imported => {
                light_imported(frame, self.is_toon);
                None
            }
        }
    }
}

fn light_anime(frame: &mut Frame, head: Option<Head>, orbit: &Orbit) -> FigureId {
    let toward = Quat::from_rotation_y(orbit.yaw()) * TOON_LIGHT;
    frame
        .look(anime(orbit.radius()))
        .tone_mapping(ToneMapping::Clamp)
        .ambient(Vec3::splat(TOON_AMBIENT))
        .light(
            Light::directional(-toward)
                .intensity(TOON_KEY)
                .source_size(TOON_PENUMBRA)
                .shadow(ShadowQuality::High),
        )
        .figure(Figure {
            head,
            shadow: ShadowQuality::High,
            ..Figure::default()
        })
}

fn anime(radius: f32) -> Look {
    let mut composite = Composite::passthrough();
    let scene = composite.output;
    let glow = composite.node(
        Glow {
            bloom: BLOOM,
            threshold: BLOOM_THRESHOLD,
            diffusion: 0.0,
            streaks: 0.0,
            flare: 0.0,
            ..Glow::default()
        },
        [(Composite::IMAGE, scene), (Glow::SOURCE, scene)],
    );
    composite.output(CompositeInput::Node(glow));
    composite.push(Operation::Tonemap(Tonemap {
        tone: Tone::Clamp,
        ..Tonemap::default()
    }));
    Look {
        environment: Environment::None,
        fog: Fog {
            density: 0.0,
            ..Fog::default()
        },
        shadows: Shadows {
            tier: Tier::ScreenSpace,
            screen: ScreenShadows {
                strength: 0.0,
                ..ScreenShadows::default()
            },
            ..Shadows::default()
        },
        occlusion: Occlusion {
            tier: Tier::ScreenSpace,
            radius: radius * OCCLUSION_REACH,
            ..Occlusion::default()
        },
        reflections: Reflections {
            strength: 0.0,
            ..Reflections::default()
        },
        illumination: Illumination {
            strength: 0.0,
            ..Illumination::default()
        },
        composite,
        ..Look::default()
    }
}

fn light_imported(frame: &mut Frame, is_toon: bool) {
    if is_toon {
        frame
            .tone_mapping(ToneMapping::Clamp)
            .ambient(Vec3::splat(PLAIN_AMBIENT))
            .light(
                Light::directional(Vec3::new(-0.35, -0.6, -0.7))
                    .intensity(PLAIN_KEY)
                    .shadow(ShadowQuality::None),
            );
        return;
    }
    frame
        .ambient(Vec3::splat(AMBIENT))
        .light(
            Light::directional(Vec3::new(-0.4, -0.9, -0.5))
                .intensity(KEY)
                .shadow(ShadowQuality::Medium),
        )
        .light(
            Light::directional(Vec3::new(0.6, -0.2, 0.5))
                .intensity(FILL)
                .shadow(ShadowQuality::None),
        );
}
