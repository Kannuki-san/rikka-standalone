use std::sync::Arc;

use animator_cast::{Figure, FigureId, Subject};
use animator_cloth::PhysicsMode;
use animator_edit::{Change, Key, KeyId};
use animator_inspector::{ClothEditing, ClothesEditing, Dial, Pane};
use animator_sheet::Lane;
use animator_stage::FastenerDraft;
use animator_viewport::{FastenerAim, FastenerMark, FastenerSpot};
use animator_wardrobe::{Closed, FastenerKey, Travel};
use rikka_model::{Fabric, Fastener, FastenerKind, Garment, Garments, NodeId, Sliders};
use rikka_physics_tailor::{ClothSettings, FastenerSettings, Strength, VertexKey};
use rustc_hash::FxHashSet;

use crate::animator::Animator;

pub(super) fn garments(figure: &Figure) -> Option<&Garments> {
    figure.cloth.analysis()?.garments()
}

fn fastener<'a>(figure: &'a Figure, name: &str) -> Option<&'a Fastener> {
    garments(figure)?
        .fasteners()
        .find(|fastener| fastener.name == name)
}

fn spots(garments: &Garments, own: &Garment, fastener: &Fastener) -> Vec<FastenerSpot> {
    let place = |node: NodeId, first: u32, vertex: u32| VertexKey::new(node, first + vertex);
    fastener
        .links
        .iter()
        .filter_map(|link| {
            let other = garments.garments.get(link.to.garment)?;
            Some(FastenerSpot {
                at: link.at,
                ends: [
                    place(own.node, own.first, link.from),
                    place(other.node, other.first, link.to.vertex),
                ],
            })
        })
        .collect()
}

impl Animator {
    pub(super) fn shows_fasteners(&self) -> bool {
        self.controls.pane == Pane::Physics
            && !self.controls.painting
            && self.physics
            && ClothEditing::chosen_figure(self).is_some_and(|figure| {
                figure.physics.mode == PhysicsMode::Mesh
                    && garments(figure)
                        .is_some_and(|garments| garments.fasteners().next().is_some())
            })
    }

    pub(crate) fn fastener_aim(&self) -> Option<FastenerAim> {
        if self.transport.is_playing() || !self.shows_fasteners() {
            return None;
        }
        let figure = ClothEditing::chosen_figure(self)?;
        let garments = garments(figure)?;
        let frame = self.transport.frame() as f32;
        let marks: Arc<[FastenerMark]> = garments
            .garments
            .iter()
            .flat_map(|own| own.fasteners.iter().map(move |fastener| (own, fastener)))
            .map(|(own, fastener)| {
                let travel = Travel::of(fastener.kind);
                FastenerMark {
                    name: fastener.name.clone(),
                    spots: spots(garments, own, fastener),
                    travel,
                    opens_both_ways: fastener.kind == FastenerKind::Zipper(Sliders::Two),
                    closed: figure.take.outfit.closed(&fastener.name, frame, travel),
                }
            })
            .collect();
        Some(FastenerAim {
            figure: figure.id,
            marks,
        })
    }

    fn closed_now(&self, wearer: FigureId, name: &str) -> Option<Closed> {
        let figure = self.cast.figure(wearer)?;
        let travel = Travel::of(fastener(figure, name)?.kind);
        let frame = self.transport.frame() as f32;
        Some(figure.take.outfit.closed(name, frame, travel))
    }

    pub(crate) fn fasten(&mut self, wearer: FigureId, name: String, closed: Closed) {
        if self.transport.is_playing() {
            self.transport.pause();
        }
        self.controls.cloth_draft = None;
        self.stage.lock().draft_fastener(None);
        let frame = self.transport.frame();
        self.lay(
            Subject::Figure(wearer),
            vec![Key::Fastener(FastenerKey {
                fastener: name,
                frame,
                closed,
            })],
        );
    }

    pub(super) fn key_fastener(&mut self, wearer: Subject, name: String) {
        let Subject::Figure(id) = wearer else {
            return;
        };
        if let Some(closed) = self.closed_now(id, &name) {
            self.fasten(id, name, closed);
        }
    }

    pub(super) fn draft_fastener(&mut self, dial: Dial, value: f32) {
        let (Dial::ClosedFrom(number) | Dial::ClosedTo(number)) = dial else {
            return;
        };
        let Some(figure) = ClothEditing::chosen_figure(self) else {
            return;
        };
        let Some(name) = garments(figure)
            .and_then(|garments| garments.fasteners().nth(number))
            .map(|fastener| fastener.name.clone())
        else {
            return;
        };
        let id = figure.id;
        let Some(before) = self.closed_now(id, &name) else {
            return;
        };
        let closed = match dial {
            Dial::ClosedFrom(_) => before.beginning_at(value),
            _ => before.ending_at(value),
        };
        self.stage.lock().draft_fastener(Some(FastenerDraft {
            figure: id,
            fastener: name,
            closed,
        }));
    }

    fn change_clothes(&mut self, change: impl FnOnce(&mut ClothSettings)) {
        let Some(Subject::Figure(id)) = self.subject else {
            return;
        };
        self.controls.cloth_draft = None;
        self.edit_cloth_settings(id, change);
    }

    pub(crate) fn change_fastener(
        &mut self,
        id: FigureId,
        name: &str,
        change: impl FnOnce(FastenerSettings) -> FastenerSettings,
    ) {
        self.edit_cloth_settings(id, |cloth_settings| {
            let before = cloth_settings.fastener(name);
            cloth_settings.set_fastener(name, change(before));
        });
    }
}

fn unfolded(open: &mut Option<String>, name: &str) {
    *open = match open.as_deref() == Some(name) {
        true => None,
        false => Some(name.to_owned()),
    };
}

impl ClothesEditing for Animator {
    fn unfold_garment(&mut self, garment: &str) {
        self.controls.cloth_draft = None;
        unfolded(&mut self.controls.open_garment, garment);
    }

    fn unfold_fastener(&mut self, fastener: &str) {
        self.controls.cloth_draft = None;
        unfolded(&mut self.controls.open_fastener, fastener);
    }

    fn set_fabric(&mut self, garment: &str, fabric: Option<Fabric>) {
        self.change_clothes(|cloth_settings| cloth_settings.set_fabric(garment, fabric));
    }

    fn close_fastener(&mut self, fastener: &str, closed: Closed) {
        if let Some(Subject::Figure(id)) = self.subject {
            self.fasten(id, fastener.to_owned(), closed);
        }
    }

    fn toggle_fastener_key(&mut self, fastener: &str) {
        let Some(wearer @ Subject::Figure(id)) = self.subject else {
            return;
        };
        let frame = self.transport.frame();
        let is_here = self
            .cast
            .figure(id)
            .is_some_and(|figure| figure.take.outfit.fasteners.key(fastener, frame).is_some());
        if !is_here {
            return self.key_fastener(wearer, fastener.to_owned());
        }
        let ids: FxHashSet<KeyId> =
            std::iter::once(KeyId::new(Lane::Fastener(fastener.to_owned()), frame)).collect();
        if let Some(motion) = self.motion_of(wearer) {
            self.commit(wearer, Change::deleting(&motion, &ids));
        }
    }

    fn set_fastener_strength(&mut self, fastener: &str, strength: Strength) {
        if let Some(Subject::Figure(id)) = self.subject {
            self.controls.cloth_draft = None;
            self.change_fastener(id, fastener, |before| FastenerSettings {
                strength: Some(strength),
                ..before
            });
        }
    }

    fn set_fastener_place(&mut self, fastener: &str, place: f32) {
        if let Some(Subject::Figure(id)) = self.subject {
            self.controls.cloth_draft = None;
            self.change_fastener(id, fastener, |before| FastenerSettings {
                place: Some(place),
                ..before
            });
        }
    }
}
