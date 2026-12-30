use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

/// One of the numbers of a [`Fabric`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FabricMeasure {
    Weight,
    Thickness,
    Stretch,
    Bend,
    Friction,
    Damping,
}

impl FabricMeasure {
    pub const ALL: [FabricMeasure; 6] = [
        FabricMeasure::Weight,
        FabricMeasure::Thickness,
        FabricMeasure::Stretch,
        FabricMeasure::Bend,
        FabricMeasure::Friction,
        FabricMeasure::Damping,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            FabricMeasure::Weight => "weight",
            FabricMeasure::Thickness => "thickness",
            FabricMeasure::Stretch => "stretch",
            FabricMeasure::Bend => "bend",
            FabricMeasure::Friction => "friction",
            FabricMeasure::Damping => "damping",
        }
    }

    /// What a fabric can have.
    #[must_use]
    pub fn range(self) -> RangeInclusive<f32> {
        match self {
            FabricMeasure::Weight => f32::MIN_POSITIVE..=20.0,
            FabricMeasure::Thickness => 0.0..=0.05,
            FabricMeasure::Stretch => f32::MIN_POSITIVE..=1e7,
            FabricMeasure::Bend => 0.0..=10.0,
            FabricMeasure::Friction => 0.0..=5.0,
            FabricMeasure::Damping => 0.0..=1.0,
        }
    }

    #[must_use]
    pub fn of(self, fabric: &Fabric) -> f32 {
        match self {
            FabricMeasure::Weight => fabric.weight,
            FabricMeasure::Thickness => fabric.thickness,
            FabricMeasure::Stretch => fabric.stretch,
            FabricMeasure::Bend => fabric.bend,
            FabricMeasure::Friction => fabric.friction,
            FabricMeasure::Damping => fabric.damping,
        }
    }

    pub fn set(self, fabric: &mut Fabric, value: f32) {
        *match self {
            FabricMeasure::Weight => &mut fabric.weight,
            FabricMeasure::Thickness => &mut fabric.thickness,
            FabricMeasure::Stretch => &mut fabric.stretch,
            FabricMeasure::Bend => &mut fabric.bend,
            FabricMeasure::Friction => &mut fabric.friction,
            FabricMeasure::Damping => &mut fabric.damping,
        } = value;
    }
}

/// A cloth in physical units.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fabric {
    /// In kilograms per square metre.
    pub weight: f32,
    /// In metres.
    pub thickness: f32,
    /// Resistance to stretching, in newtons per metre.
    pub stretch: f32,
    /// Resistance to bending, in newton metres.
    pub bend: f32,
    /// The coefficient of friction against skin and other cloth.
    pub friction: f32,
    /// The share of critical damping, from 0 to 1.
    pub damping: f32,
}

impl Fabric {
    pub const COTTON: Fabric = Fabric {
        weight: 0.15,
        thickness: 0.0004,
        stretch: 3000.0,
        bend: 1.5e-5,
        friction: 0.5,
        damping: 0.4,
    };
    pub const COATING: Fabric = Fabric {
        weight: 0.35,
        thickness: 0.0015,
        stretch: 4000.0,
        bend: 8e-5,
        friction: 0.6,
        damping: 0.5,
    };
    pub const DENIM: Fabric = Fabric {
        weight: 0.4,
        thickness: 0.0009,
        stretch: 9000.0,
        bend: 1.2e-4,
        friction: 0.6,
        damping: 0.5,
    };
    pub const KNIT: Fabric = Fabric {
        weight: 0.25,
        thickness: 0.0015,
        stretch: 250.0,
        bend: 8e-6,
        friction: 0.6,
        damping: 0.5,
    };
    pub const SILK: Fabric = Fabric {
        weight: 0.07,
        thickness: 0.0002,
        stretch: 3000.0,
        bend: 4e-6,
        friction: 0.25,
        damping: 0.3,
    };
    pub const LEATHER: Fabric = Fabric {
        weight: 0.8,
        thickness: 0.0014,
        stretch: 15000.0,
        bend: 5e-4,
        friction: 0.6,
        damping: 0.6,
    };
    pub const ALL: [(&'static str, Fabric); 6] = [
        ("cotton", Fabric::COTTON),
        ("coating", Fabric::COATING),
        ("denim", Fabric::DENIM),
        ("knit", Fabric::KNIT),
        ("silk", Fabric::SILK),
        ("leather", Fabric::LEATHER),
    ];

    #[must_use]
    pub fn is_valid(&self) -> bool {
        FabricMeasure::ALL
            .iter()
            .all(|measure| measure.range().contains(&measure.of(self)))
    }

    /// The known fabric with these values.
    #[must_use]
    pub fn name(&self) -> Option<&'static str> {
        let known = Fabric::ALL.iter().find(|(_, fabric)| fabric == self);
        known.map(|(name, _)| *name)
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Fabric> {
        let known = Fabric::ALL.iter().find(|(known, _)| *known == name);
        known.map(|(_, fabric)| *fabric)
    }
}
