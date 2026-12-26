use std::collections::HashMap;

use rikka_nt_graphics::{ColorSpace, Coloring, Light, Mastering};
use rikka_wayland::Display;
use rikka_wayland_client::Route;
use rikka_wayland_client::wl_output::WlOutput;
use rikka_wayland_client::wl_surface::WlSurface;
use rikka_wayland_client::wp_color_management_output_v1::WpColorManagementOutputV1;
use rikka_wayland_client::wp_color_management_surface_v1::WpColorManagementSurfaceV1;
use rikka_wayland_client::wp_color_manager_v1::{
    self, Feature, Primaries, RenderIntent, TransferFunction, WpColorManagerV1,
};
use rikka_wayland_client::wp_image_description_info_v1;
use rikka_wayland_client::wp_image_description_v1::{self, WpImageDescriptionV1};

const OF_SCREEN: u64 = 0;
const MOST_KEPT: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Meaning {
    coloring: Coloring,
    white: u32,
}

#[derive(Debug)]
struct Described {
    description: WpImageDescriptionV1,
    key: u64,
    is_ready: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Told {
    white: Option<u32>,
    range: Option<(u32, u32)>,
    brightest_all_over: Option<u32>,
    primaries: Option<[[f32; 2]; 4]>,
}

#[derive(Debug)]
pub(super) struct Colors {
    manager: WpColorManagerV1,
    features: Vec<Feature>,
    functions: Vec<TransferFunction>,
    primaries: Vec<Primaries>,
    intents: Vec<RenderIntent>,
    output: Option<WpColorManagementOutputV1>,
    told: Told,
    light: Light,
    known: HashMap<Meaning, Described>,
    last_key: u64,
}

#[derive(Debug, Default)]
pub(super) struct Tint {
    door: Option<WpColorManagementSurfaceV1>,
    given: Option<Meaning>,
}

impl Colors {
    pub(super) fn new(display: &Display, route: &Route) -> Option<Self> {
        Some(Self {
            manager: display.bind_optional_on(route, 1..=2)?,
            features: Vec::new(),
            functions: Vec::new(),
            primaries: Vec::new(),
            intents: Vec::new(),
            output: None,
            told: Told::default(),
            light: Light::USUAL,
            known: HashMap::new(),
            last_key: OF_SCREEN,
        })
    }

    pub(super) fn learn(&mut self, event: wp_color_manager_v1::Event) {
        use wp_color_manager_v1::Event;
        match event {
            Event::SupportedFeature {
                feature: Ok(feature),
            } => self.features.push(feature),
            Event::SupportedTfNamed { tf: Ok(function) } => self.functions.push(function),
            Event::SupportedPrimariesNamed {
                primaries: Ok(primaries),
            } => self.primaries.push(primaries),
            Event::SupportedIntent {
                render_intent: Ok(intent),
            } => self.intents.push(intent),
            _ => {}
        }
    }

    pub(super) fn watch(&mut self, output: &WlOutput) {
        self.output = Some(self.manager.get_output(output));
        self.ask();
    }

    pub(super) fn ask(&self) {
        if let Some(output) = &self.output {
            output.get_image_description().set_key(OF_SCREEN);
        }
    }

    pub(super) fn described(
        &mut self,
        description: &WpImageDescriptionV1,
        event: &wp_image_description_v1::Event,
    ) -> bool {
        use wp_image_description_v1::Event;
        let Some(key) = description.key::<u64>() else {
            return false;
        };
        let is_ready = matches!(event, Event::Ready { .. } | Event::Ready2 { .. });
        if key == OF_SCREEN {
            if is_ready {
                self.told = Told::default();
                description.get_information();
            }
            description.destroy();
            return false;
        }
        if let Event::Failed { msg, .. } = event {
            tracing::warn!("display refuses colours: {msg}");
        }
        let mut known = self.known.values_mut();
        match known.find(|described| described.key == key) {
            Some(described) if is_ready => {
                described.is_ready = true;
                true
            }
            _ => false,
        }
    }

    pub(super) fn informed(
        &mut self,
        event: &wp_image_description_info_v1::Event,
    ) -> Option<Light> {
        use wp_image_description_info_v1::Event;
        const MILLIONTHS: f32 = 1_000_000.0;
        match *event {
            Event::Luminances { reference_lum, .. } => self.told.white = Some(reference_lum),
            Event::TargetLuminance { min_lum, max_lum } => {
                self.told.range = Some((min_lum, max_lum));
            }
            Event::TargetMaxFall { max_fall } => self.told.brightest_all_over = Some(max_fall),
            Event::TargetPrimaries {
                r_x,
                r_y,
                g_x,
                g_y,
                b_x,
                b_y,
                w_x,
                w_y,
            } => {
                let points = [[r_x, r_y], [g_x, g_y], [b_x, b_y], [w_x, w_y]];
                self.told.primaries =
                    Some(points.map(|point| point.map(|value| value as f32 / MILLIONTHS)));
            }
            Event::Done => {
                self.light = self.told.light();
                return Some(self.light);
            }
            _ => {}
        }
        None
    }

    pub(super) fn spaces(&self) -> Vec<ColorSpace> {
        let has = |primaries, function| {
            self.features.contains(&Feature::Parametric)
                && self.intents.contains(&RenderIntent::Perceptual)
                && self.primaries.contains(&primaries)
                && self.functions.contains(&function)
        };
        let mut spaces = Vec::new();
        if has(Primaries::Srgb, TransferFunction::ExtLinear) {
            spaces.push(ColorSpace::ScRgb);
        }
        if has(Primaries::Bt2020, TransferFunction::St2084Pq) {
            spaces.push(ColorSpace::Hdr10);
        }
        spaces
    }

    pub(super) fn prepare(&mut self) {
        for space in self.spaces() {
            let coloring = Coloring {
                space,
                mastering: None,
            };
            let meaning = self.meaning(coloring);
            self.description(meaning);
        }
    }

    fn meaning(&self, coloring: Coloring) -> Meaning {
        const USUAL_FOR_HDR: u32 = 203;
        let is_bright = self.light.is_high || coloring.space != ColorSpace::Hdr10;
        Meaning {
            coloring,
            white: if is_bright {
                self.light.white as u32
            } else {
                USUAL_FOR_HDR
            },
        }
    }

    fn description(&mut self, meaning: Meaning) -> Option<WpImageDescriptionV1> {
        if let Some(known) = self.known.get(&meaning) {
            return known.is_ready.then(|| known.description.clone());
        }
        if self.known.len() >= MOST_KEPT {
            for (_, old) in self.known.drain() {
                old.description.destroy();
            }
        }
        self.last_key += 1;
        let description = self.describe(meaning);
        description.set_key(self.last_key);
        self.known.insert(
            meaning,
            Described {
                description,
                key: self.last_key,
                is_ready: false,
            },
        );
        None
    }

    fn describe(&self, meaning: Meaning) -> WpImageDescriptionV1 {
        const UNIT: u32 = 80;
        const MOST: u32 = 10_000;
        let creator = self.manager.create_parametric_creator();
        let (primaries, function, brightest) = match meaning.coloring.space {
            ColorSpace::Hdr10 => (Primaries::Bt2020, TransferFunction::St2084Pq, MOST),
            ColorSpace::ScRgb | ColorSpace::Srgb => {
                (Primaries::Srgb, TransferFunction::ExtLinear, UNIT)
            }
        };
        creator.set_primaries_named(primaries);
        creator.set_tf_named(function);
        if self.features.contains(&Feature::SetLuminances) {
            creator.set_luminances(0, brightest, meaning.white);
        }
        let mastering = meaning.coloring.mastering;
        if let Some(mastering) = mastering.filter(|_| {
            self.features
                .contains(&Feature::SetMasteringDisplayPrimaries)
        }) {
            let Mastering {
                primaries,
                brightest,
                darkest,
                ..
            } = mastering;
            if primaries.iter().flatten().all(|value| *value > 0) {
                const FINER: i32 = 20;
                let [red, green, blue, white] =
                    primaries.map(|point| point.map(|value| i32::from(value) * FINER));
                creator.set_mastering_display_primaries(
                    red[0], red[1], green[0], green[1], blue[0], blue[1], white[0], white[1],
                );
            }
            if u64::from(brightest) * 10_000 > u64::from(darkest) && brightest <= MOST {
                creator.set_mastering_luminance(darkest, brightest);
            }
        }
        if let Some(mastering) = mastering {
            if mastering.brightest_pixel > 0 {
                creator.set_max_cll(mastering.brightest_pixel.into());
            }
            if mastering.brightest_picture > 0 {
                creator.set_max_fall(mastering.brightest_picture.into());
            }
        }
        creator.create()
    }

    pub(super) fn tint(
        &mut self,
        surface: &WlSurface,
        tint: &mut Tint,
        coloring: Coloring,
    ) -> bool {
        if coloring.space == ColorSpace::Srgb {
            tint.given = None;
            return tint.door.take().is_some_and(|door| {
                door.destroy();
                true
            });
        }
        let wanted = self.meaning(coloring);
        if tint.given == Some(wanted) {
            return false;
        }
        let plain = Meaning {
            coloring: Coloring {
                mastering: None,
                ..coloring
            },
            ..wanted
        };
        let mut found = None;
        for meaning in [wanted, plain] {
            if found.is_none() {
                found = self
                    .description(meaning)
                    .map(|description| (meaning, description));
            }
        }
        let Some((meaning, description)) = found.filter(|(found, _)| tint.given != Some(*found))
        else {
            return false;
        };
        let door = tint
            .door
            .get_or_insert_with(|| self.manager.get_surface(surface));
        door.set_image_description(&description, RenderIntent::Perceptual);
        tint.given = Some(meaning);
        true
    }
}

impl Tint {
    pub(super) fn destroy(&mut self) {
        if let Some(door) = self.door.take() {
            door.destroy();
        }
    }
}

impl Told {
    fn light(self) -> Light {
        const TEN_THOUSANDTHS: f32 = 10_000.0;
        let (Some(white), Some((darkest, brightest))) = (self.white, self.range) else {
            return Light::USUAL;
        };
        if brightest <= white {
            return Light::USUAL;
        }
        let brightest = brightest as f32;
        Light {
            is_high: true,
            darkest: darkest as f32 / TEN_THOUSANDTHS,
            brightest,
            brightest_all_over: self
                .brightest_all_over
                .map_or(brightest, |all_over| all_over as f32),
            white: white as f32,
            primaries: self.primaries.unwrap_or(Light::USUAL.primaries),
        }
    }
}
