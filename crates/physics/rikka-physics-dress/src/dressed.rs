use std::sync::Arc;

use glam::Vec3;
use rikka_gpu::Compute;
use rikka_humanoid::Anatomy;
use rikka_model_core::{Model, Swings};
use rikka_physics_cloth::{Cloth, Drape, FigureId, Inputs, READBACK_LAG, Strain};
use rikka_physics_tailor::{
    Budget, Closing, ClothAsset, ClothSettings, Fastener, Fastening, Handling, Quality,
};
use rikka_physics_trial::{Act, Arms, Hands, Trial};

use crate::error::{Error, Result};
use crate::fit::{Fit, Fitter, Sight};
use crate::pull::Hold;
use crate::ways::Ways;

/// A figure at a trial, with its clothes as cloth.
pub struct Dressed {
    trial: Trial,
    asset: Arc<ClothAsset>,
    cloth: Cloth,
    figure: FigureId,
    fitter: Fitter,
    ways: Ways,
    closings: Vec<Closing>,
    released: Vec<bool>,
    hold: Option<Hold>,
    clock: f64,
}

const GETTING_READY: usize = 60;
const _: () = assert!(Trial::MOST_STEPS <= READBACK_LAG);

impl std::fmt::Debug for Dressed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dressed")
            .field("trial", &self.trial)
            .field("garments", &self.asset.garments)
            .finish_non_exhaustive()
    }
}

impl Dressed {
    /// A figure at rest. A figure without cloth is an error.
    pub fn new(compute: &Compute, model: Arc<Model>, quality: Quality) -> Result<Dressed> {
        let anatomy = Anatomy::recognize(&model);
        let asset = ClothAsset::build(
            &model,
            &anatomy,
            &ClothSettings::new(),
            Budget::from(quality),
        )?;
        if asset.pieces.is_empty() {
            return Err(Error::Bare);
        }
        let asset = Arc::new(asset);
        let mut cloth = Cloth::builder()
            .gravity(Vec3::NEG_Y * Swings::GRAVITY)
            .rate(Trial::RATE)
            .floor(0.0)
            .quality(quality)
            .build(compute)?;
        let figure = cloth.add_figure(Arc::clone(&asset))?;
        Ok(Dressed {
            trial: Trial::new(model)?,
            cloth,
            figure,
            fitter: Fitter::new(&asset, &anatomy),
            ways: Ways::new(&anatomy),
            closings: (0..asset.fasteners.len()).map(Closing::closed).collect(),
            released: vec![false; asset.pieces.len()],
            hold: None,
            clock: 0.0,
            asset,
        })
    }

    #[must_use]
    pub fn trial(&self) -> &Trial {
        &self.trial
    }

    pub fn trial_mut(&mut self) -> &mut Trial {
        &mut self.trial
    }

    /// Begins a movement. Clothes that have not hung yet are put on as they are modelled, and hang
    /// in the pose it starts in.
    pub fn begin(&mut self, act: Act) -> Result<()> {
        self.trial.begin(act);
        self.get_ready()
    }

    fn get_ready(&mut self) -> Result<()> {
        if self.clock == 0.0 && self.trial.is_acting() {
            for _ in 0..GETTING_READY {
                self.trial.step(&Hands::default())?;
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn garments(&self) -> &[String] {
        &self.asset.garments
    }

    #[must_use]
    pub fn fasteners(&self) -> &[Fastener] {
        &self.asset.fasteners
    }

    /// The stretch of a fastener that is closed, as shares of its length, if any is.
    #[must_use]
    pub fn closed(&self, fastener: usize) -> Option<[f32; 2]> {
        let closing = self.closings.get(fastener)?;
        (closing.from < closing.to).then_some([closing.from, closing.to])
    }

    /// Closes a stretch of a fastener and opens the rest of it.
    pub fn fasten(&mut self, name: &str, closed: Option<[f32; 2]>) -> Result<()> {
        let fastener = self
            .asset
            .fasteners
            .iter()
            .position(|fastener| fastener.name == name)
            .ok_or_else(|| Error::UnknownFastener(name.to_owned()))?;
        self.closings[fastener] = match closed {
            Some([from, to]) => Closing { fastener, from, to },
            None => Closing::open(fastener),
        };
        Ok(())
    }

    fn garment(&self, name: &str) -> Result<u32> {
        let known = self.asset.garments.iter().position(|known| known == name);
        known
            .map(|garment| garment as u32)
            .ok_or_else(|| Error::UnknownGarment(name.to_owned()))
    }

    /// Cuts loose everything that is sewn to the body and moves with a garment.
    pub fn release(&mut self, garment: &str) -> Result<()> {
        let garment = self.garment(garment)?;
        for (piece, released) in self.asset.pieces.iter().zip(&mut self.released) {
            let has_it =
                |particle: &rikka_physics_tailor::Particle| particle.garment == Some(garment);
            *released |= piece.particles.iter().any(has_it);
        }
        Ok(())
    }

    fn is_open(&self, garment: u32) -> bool {
        self.asset.pieces.iter().any(|piece| {
            piece.ties.iter().any(|tie| {
                let is_own = tie.ends.iter().any(|&end| {
                    let particle = &piece.particles[end as usize];
                    particle.garment == Some(garment)
                });
                is_own && !self.closings[tie.fastener as usize].holds(tie.at)
            })
        })
    }

    /// Takes hold of a garment all over and draws it away, in metres per second. What is around an
    /// arm or a leg goes along it to its end first, hands wait for where the cloth is caught, what
    /// is open is held wide first, and the figure keeps its arms out of the way.
    pub fn draw(&mut self, garment: &str, speed: Vec3) -> Result<()> {
        let garment = self.garment(garment)?;
        let positions = self.positions()?;
        let is_open = self.is_open(garment);
        let hold = Hold::on(&self.asset, garment, &positions, is_open, speed);
        self.trial
            .hold_arms(match (hold.has_sleeves(), speed.y > 0.0) {
                (_, true) => Arms::Raised,
                (true, false) => Arms::Behind,
                (false, false) => Arms::Apart,
            });
        self.hold = Some(hold);
        Ok(())
    }

    /// Lets go of what [`Dressed::draw`] took hold of.
    pub fn let_go(&mut self) {
        self.hold = None;
        self.trial.hold_arms(Arms::Hanging);
    }

    /// Puts the clothes back on as they are modelled and begins the movement anew. Fasteners stay
    /// as they are.
    pub fn restart(&mut self) -> Result<()> {
        self.trial.restart()?;
        self.cloth.reset()?;
        self.released.fill(false);
        self.hold = None;
        self.clock = 0.0;
        self.get_ready()
    }

    /// Lets time pass, and tells whether anything moved.
    pub fn pass(&mut self, seconds: f32, hands: &Hands) -> Result<bool> {
        let steps = self.trial.due(seconds);
        for _ in 0..steps {
            self.step(hands)?;
        }
        Ok(steps > 0)
    }

    /// One sixtieth of a second.
    pub fn step(&mut self, hands: &Hands) -> Result<()> {
        let seconds = Trial::RATE.recip();
        self.trial.step(hands)?;
        self.clock += f64::from(seconds);
        if self.hold.is_some() {
            let positions = self.positions()?;
            if let Some(hold) = &mut self.hold {
                hold.go_on(&positions, &self.ways, self.trial.instance(), seconds);
            }
        }
        let fastenings = self
            .asset
            .pieces
            .iter()
            .zip(&self.released)
            .filter(|(_, released)| **released)
            .map(|(piece, _)| Fastening {
                piece: piece.key,
                hold: 0.0,
            });
        let handling = Handling {
            grabs: self.hold.iter().flat_map(Hold::grabs).collect(),
            touches: Vec::new(),
            fastenings: fastenings.collect(),
            closings: self.closings.clone(),
        };
        let inputs = Inputs::new()
            .figure(self.figure, self.trial.instance())
            .wind(hands.wind)
            .handling(self.figure, handling);
        self.cloth.advance(self.clock, &inputs)?;
        Ok(())
    }

    /// Where the clothes are now, to be drawn in place of the meshes of the model.
    pub fn drapes(&self) -> Result<Vec<Drape>> {
        Ok(self.cloth.drapes(self.figure)?)
    }

    fn positions(&self) -> Result<Vec<Vec3>> {
        Ok(self.cloth.read_positions(&[self.figure])?.remove(0))
    }

    /// Measures every garment as it sits now.
    pub fn fits(&self) -> Result<Vec<Fit>> {
        let positions = self.positions()?;
        Ok(self.fitter.fits(&Sight {
            asset: &self.asset,
            positions: &positions,
            body: self.cloth.read_body(self.figure)?,
            instance: self.trial.instance(),
        }))
    }

    /// What every fastener bears, in the order of [`Dressed::fasteners`].
    pub fn strains(&self) -> Result<Vec<Strain>> {
        Ok(self.cloth.read_fasteners(self.figure)?)
    }
}
