use std::sync::Arc;

use animator_assistant::{FastenChange, PieceRequest};
use animator_cast::{Figure, FigureId, Garment, Subject};
use animator_cloth::{FigurePhysics, Knob, PhysicsMode, kind_id, preset_id};
use animator_edit::Key;
use animator_inspector::ClothEditing;
use animator_wardrobe::{Closed, FastenerKey, Travel};
use rikka_model::{Fabric, Garments};
use rikka_physics_bones::RigSource;
use rikka_physics_tailor::{
    AnalyzedPiece, ClothAnalysis, ClothTuning, FastenerSettings, Strength, fastener_place,
};
use serde_json::{Map, Value as Json, json};

use super::{Outcome, ServeError, round};
use crate::animator::Animator;

impl Animator {
    fn analyzed_cloth(
        &mut self,
        id: FigureId,
        figure: &str,
    ) -> Result<Arc<ClothAnalysis>, ServeError> {
        self.analyze_now(id)
            .ok_or_else(|| ServeError::SubjectRemoved {
                name: figure.to_owned(),
            })?
            .map_err(ServeError::Cloth)
    }

    pub(super) fn read_cloth(&mut self, figure: &str) -> Outcome {
        let id = self.figure_called(figure)?;
        let analysis = self.analyzed_cloth(id, figure)?;
        let Some(cast_figure) = self.cast.figure(id) else {
            return Err(ServeError::SubjectRemoved {
                name: figure.to_owned(),
            });
        };
        let cloth_settings = cast_figure.cloth.cloth_settings();
        let pieces: Vec<Json> = analysis
            .pieces()
            .iter()
            .map(|piece| {
                let garment = Garment::new(cloth_settings, piece);
                let tuning = described(&garment.tuning);
                json!({
                    "piece": piece.name,
                    "kind": kind_id(piece.kind),
                    "preset": preset_id(garment.preset),
                    "suggested": preset_id(piece.suggested_preset),
                    "enabled": garment.enabled,
                    "layer": garment.layer.map_or_else(|| json!("auto"), |layer| json!(layer + 1)),
                    "feel": tuning,
                    "detailed": garment.detailed,
                })
            })
            .collect();
        let counts = cast_figure.rig.counts();
        let source = match cast_figure.rig.source() {
            RigSource::Empty => "none",
            RigSource::PmxBodies => "pmx_bodies",
            RigSource::VrmSprings => "vrm_springs",
            RigSource::Swings => "swings",
            RigSource::Guess => "guess",
        };
        let frame = self.transport.frame() as f32;
        let garments = analysis.garments().map(|garments| {
            let garments = garments.garments.iter();
            garments
                .map(|garment| told(cast_figure, garment, frame))
                .collect::<Vec<Json>>()
        });
        let mut described = json!({
            "physics": cast_figure.physics.mode.id(),
            "bones": {
                "source": source,
                "bodies": counts.bodies,
                "joints": counts.joints,
                "chains": counts.chains,
                "bones": counts.bones,
                "gravity": round(cast_figure.physics.gravity),
            },
            "quality": self.cloth_quality().name(),
            "feel": described(&cloth_settings.tuning()),
        });
        match garments {
            Some(garments) => described["garments"] = Json::Array(garments),
            None => described["pieces"] = Json::Array(pieces),
        }
        Ok(described)
    }

    fn garments_of(&mut self, figure: &str) -> Result<(FigureId, Arc<ClothAnalysis>), ServeError> {
        let id = self.figure_called(figure)?;
        let analysis = self.analyzed_cloth(id, figure)?;
        match analysis
            .garments()
            .is_some_and(|garments| !garments.is_empty())
        {
            true => Ok((id, analysis)),
            false => Err(ServeError::NoGarments {
                figure: figure.to_owned(),
            }),
        }
    }

    pub(super) fn make_of(&mut self, figure: &str, garment: &str, fabric: Fabric) -> Outcome {
        let (id, analysis) = self.garments_of(figure)?;
        let garments = analysis.garments().into_iter();
        let names: Vec<&str> = garments
            .flat_map(|garments| &garments.garments)
            .map(|garment| garment.name.as_str())
            .collect();
        if !names.contains(&garment) {
            return Err(ServeError::Refused(rikka_assist_steps::unknown(
                "garment", garment, names,
            )));
        }
        self.edit_cloth_settings(id, |cloth_settings| {
            cloth_settings.set_fabric(garment, Some(fabric));
        });
        Ok(Json::Null)
    }

    pub(super) fn set_fastener_of(&mut self, change: &FastenChange) -> Outcome {
        let (id, analysis) = self.garments_of(&change.figure)?;
        let garments = analysis.garments().into_iter();
        let names: Vec<&str> = garments
            .flat_map(Garments::fasteners)
            .map(|fastener| fastener.name.as_str())
            .collect();
        if !names.contains(&change.fastener.as_str()) {
            return Err(ServeError::Refused(rikka_assist_steps::unknown(
                "fastener",
                &change.fastener,
                names,
            )));
        }
        if change.strength.is_some() || change.place.is_some() {
            self.change_fastener(id, &change.fastener, |before| FastenerSettings {
                strength: change
                    .strength
                    .map(|newtons| Strength::of((newtons > 0.0).then_some(newtons)))
                    .or(before.strength),
                place: change.place.or(before.place),
            });
        }
        if let Some([from, to]) = change.closed {
            let frame = change.frame.unwrap_or_else(|| self.transport.frame());
            self.lay(
                Subject::Figure(id),
                vec![Key::Fastener(FastenerKey {
                    fastener: change.fastener.clone(),
                    frame,
                    closed: Closed::new(from, to),
                })],
            );
        }
        Ok(Json::Null)
    }

    pub(super) fn set_cloth(
        &mut self,
        figure: &str,
        physics: Option<PhysicsMode>,
        gravity: Option<f32>,
        whole: &[(Knob, f32)],
        orders: &[PieceRequest],
    ) -> Outcome {
        let id = self.figure_called(figure)?;
        let restyles = !whole.is_empty() || !orders.is_empty();
        let chosen = match restyles {
            true => self.chosen_pieces(id, figure, orders)?,
            false => Vec::new(),
        };
        self.edit_figure_physics(id, |current| {
            let current = FigurePhysics {
                mode: physics.unwrap_or(current.mode),
                ..current
            };
            current.with_gravity(gravity.unwrap_or(current.gravity))
        });
        if restyles {
            self.restyle(id, whole, chosen);
        }
        Ok(Json::Null)
    }

    fn chosen_pieces(
        &mut self,
        id: FigureId,
        figure: &str,
        orders: &[PieceRequest],
    ) -> Result<Vec<(AnalyzedPiece, PieceRequest)>, ServeError> {
        let analysis = self.analyzed_cloth(id, figure)?;
        orders
            .iter()
            .map(|request| {
                analysis
                    .pieces()
                    .iter()
                    .find(|piece| piece.name == request.piece)
                    .cloned()
                    .map(|piece| (piece, request.clone()))
                    .ok_or_else(|| unknown(figure, &request.piece, analysis.pieces()))
            })
            .collect()
    }

    fn restyle(
        &mut self,
        id: FigureId,
        whole: &[(Knob, f32)],
        chosen: Vec<(AnalyzedPiece, PieceRequest)>,
    ) {
        let Some(figure) = self.cast.figure(id) else {
            return;
        };
        let mut cloth_settings = (**figure.cloth.cloth_settings()).clone();
        let mut tuning = cloth_settings.tuning();
        for (knob, value) in whole {
            knob.set(&mut tuning, *value);
        }
        cloth_settings.set_tuning(tuning);
        for (piece, request) in chosen {
            let settings = cloth_settings.settings_mut(&piece);
            if request.reset {
                settings.tuning = ClothTuning::NEUTRAL;
                settings.style = None;
            }
            if let Some(preset) = request.preset {
                settings.preset = Some(preset);
                settings.style = None;
            }
            if let Some(enabled) = request.enabled {
                settings.enabled = enabled;
            }
            for (knob, value) in request.feel {
                knob.set(&mut settings.tuning, value);
                settings.style = None;
            }
        }
        self.apply_cloth_settings(id, Arc::new(cloth_settings));
    }
}

fn told(figure: &Figure, garment: &rikka_model::Garment, frame: f32) -> Json {
    let fasteners: Vec<Json> = garment
        .fasteners
        .iter()
        .enumerate()
        .map(|(at, fastener)| {
            let travel = Travel::of(fastener.kind);
            let closed = figure.take.outfit.closed(&fastener.name, frame, travel);
            json!({
                "fastener": fastener.name,
                "title": fastener.title,
                "kind": fastener.kind.name(),
                "closed": [round(closed.from), round(closed.to)],
                "strength": fastener.strength.map(round),
                "place": fastener_place(&figure.model, garment, at).map(round),
            })
        })
        .collect();
    let fabric = garment.fabrics.first();
    json!({
        "garment": garment.name,
        "title": garment.title,
        "fabric": fabric.map(|fabric| fabric.name().unwrap_or("adjusted")),
        "held": garment.holds.iter().map(|hold| hold.name.as_str()).collect::<Vec<&str>>(),
        "fasteners": fasteners,
    })
}

fn described(tuning: &ClothTuning) -> Map<String, Json> {
    Knob::ALL
        .into_iter()
        .map(|knob| (knob.id().to_owned(), round(knob.get(tuning))))
        .collect()
}

fn unknown(figure: &str, piece: &str, pieces: &[AnalyzedPiece]) -> ServeError {
    match pieces.is_empty() {
        true => ServeError::NoPieces {
            figure: figure.to_owned(),
        },
        false => ServeError::Refused(rikka_assist_steps::unknown(
            "piece",
            piece,
            pieces.iter().map(|piece| piece.name.as_str()),
        )),
    }
}
