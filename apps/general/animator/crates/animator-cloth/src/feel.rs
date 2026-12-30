use rikka_model_core::{Fabric, FabricMeasure};

const HARDEST_PULL: f32 = 300.0;
const LIGHTEST_PULL: f32 = 1.0;

fn span(measure: FabricMeasure) -> (f32, f32, bool) {
    match measure {
        FabricMeasure::Weight => (0.03, 1.5, true),
        FabricMeasure::Thickness => (1e-4, 6e-3, true),
        FabricMeasure::Stretch => (60.0, 2e4, true),
        FabricMeasure::Bend => (1e-6, 3e-3, true),
        FabricMeasure::Friction => (0.0, 1.5, false),
        FabricMeasure::Damping => (0.0, 1.0, false),
    }
}

fn share_of(value: f32, least: f32, most: f32, by_factors: bool) -> f32 {
    let share = match by_factors {
        true => (value.max(least) / least).ln() / (most / least).ln(),
        false => (value - least) / (most - least),
    };
    share.clamp(0.0, 1.0)
}

fn value_at(share: f32, least: f32, most: f32, by_factors: bool) -> f32 {
    let share = share.clamp(0.0, 1.0);
    match by_factors {
        true => least * (most / least).powf(share),
        false => least + (most - least) * share,
    }
}

#[must_use]
pub fn feel_of(fabric: &Fabric, measure: FabricMeasure) -> f32 {
    let (least, most, by_factors) = span(measure);
    share_of(measure.of(fabric), least, most, by_factors)
}

#[must_use]
pub fn felt(fabric: Fabric, measure: FabricMeasure, share: f32) -> Fabric {
    let (least, most, by_factors) = span(measure);
    let mut felt = fabric;
    measure.set(&mut felt, value_at(share, least, most, by_factors));
    felt
}

#[must_use]
pub fn pull_share(newtons: f32) -> f32 {
    share_of(newtons, LIGHTEST_PULL, HARDEST_PULL, true)
}

#[must_use]
pub fn pull_at(share: f32) -> f32 {
    value_at(share, LIGHTEST_PULL, HARDEST_PULL, true).round()
}
