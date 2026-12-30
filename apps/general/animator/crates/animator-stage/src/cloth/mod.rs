mod fastening;

use std::sync::Arc;

use animator_cast::FigureId;
use animator_cloth::{Mirror, Surface};
use rikka_model::glam::{Mat4, Vec3};
use rikka_model::{Instance, Model, NodeId};
use rikka_physics_tailor::{ClothAnalysis, ClothSettings};

use crate::Stage;
use crate::render::Render;
use crate::scene::Scene;

pub use fastening::FastenerDraft;

#[derive(Clone, Debug)]
pub struct FigureCloth {
    pub cloth_settings: Arc<ClothSettings>,
    pub analysis: Option<Arc<ClothAnalysis>>,
    analyzed: Option<Arc<ClothSettings>>,
    pub mirror: Arc<Mirror>,
    pub revision: u64,
}

impl FigureCloth {
    pub(crate) fn current_analysis(&self) -> Option<&Arc<ClothAnalysis>> {
        self.analyzed
            .as_ref()
            .filter(|analyzed| Arc::ptr_eq(analyzed, &self.cloth_settings))
            .and(self.analysis.as_ref())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClothTool {
    Brush,
    Fasteners,
}

#[derive(Debug)]
pub struct PaintSurface {
    pub figure: FigureId,
    pub view_projection: Mat4,
    pub eye: Vec3,
    pub surface: Arc<Surface>,
}

pub(crate) struct Stance {
    model: Arc<Model>,
    transform: Mat4,
    worlds: Vec<Mat4>,
    morphs: Vec<f32>,
    surface: Arc<Surface>,
}

fn morphs(instance: &Instance) -> impl Iterator<Item = f32> + '_ {
    let nodes = (0..instance.model().nodes.len() as u32).map(NodeId);
    nodes.flat_map(|node| instance.morph_weights(node).iter().copied())
}

impl Stance {
    fn of(instance: &Instance) -> Stance {
        Stance {
            model: Arc::clone(instance.model()),
            transform: instance.transform(),
            worlds: instance.worlds().to_vec(),
            morphs: morphs(instance).collect(),
            surface: Arc::new(Surface::from_instance(instance)),
        }
    }

    fn is_of(&self, instance: &Instance) -> bool {
        Arc::ptr_eq(&self.model, instance.model())
            && self.transform == instance.transform()
            && self.worlds == instance.worlds()
            && self.morphs.iter().copied().eq(morphs(instance))
    }
}

impl Stage {
    pub fn figure_cloth_for(&self, figure: FigureId) -> Option<&FigureCloth> {
        self.scene.figure_cloth.get(&figure)
    }

    pub fn set_cloth_settings(
        &mut self,
        figure: FigureId,
        cloth_settings: Arc<ClothSettings>,
        mirror: Arc<Mirror>,
    ) {
        let revision = match self.scene.figure_cloth.get(&figure) {
            Some(figure_cloth) if Arc::ptr_eq(&figure_cloth.cloth_settings, &cloth_settings) => {
                return;
            }
            Some(figure_cloth) => figure_cloth.revision + 1,
            None => 1,
        };
        let scene = self.change();
        let (analysis, analyzed) = scene
            .figure_cloth
            .remove(&figure)
            .map_or((None, None), |figure_cloth| {
                (figure_cloth.analysis, figure_cloth.analyzed)
            });
        scene.figure_cloth.insert(
            figure,
            FigureCloth {
                cloth_settings,
                analysis,
                analyzed,
                mirror,
                revision,
            },
        );
        self.watchers.repaint();
    }

    pub fn show_analysis(&mut self, figure: FigureId, analysis: Option<Arc<ClothAnalysis>>) {
        if !self.scene.figure_cloth.contains_key(&figure) {
            return;
        }
        if let Some(figure_cloth) = self.change().figure_cloth.get_mut(&figure) {
            figure_cloth.analyzed = analysis
                .as_ref()
                .map(|_| Arc::clone(&figure_cloth.cloth_settings));
            figure_cloth.analysis = analysis;
        }
        self.watchers.repaint();
    }

    pub fn take_cloth_tool(&mut self, tool: Option<(FigureId, ClothTool)>) {
        if self.scene.cloth_tool != tool {
            self.change().cloth_tool = tool;
            self.outputs.paint_surface = None;
        }
    }

    pub fn paint_surface(&self) -> Option<&Arc<PaintSurface>> {
        self.outputs.paint_surface.as_ref()
    }
}

impl Render {
    pub(crate) fn settle_cloth_assets(&mut self, scene: &Scene) {
        self.request_cloth_assets(scene);
        self.simulation.wait_for_cloth_assets();
    }

    pub(crate) fn paint_surface_at(
        &mut self,
        scene: &Scene,
        view_projection: Mat4,
        eye: Vec3,
    ) -> Option<Arc<PaintSurface>> {
        let last = self.stance.take();
        let (figure, tool) = scene.cloth_tool?;
        if self.running && tool == ClothTool::Fasteners {
            return None;
        }
        let actor = self
            .actors
            .iter()
            .find(|actor| actor.id == figure && actor.visible)?;
        let stance = last
            .filter(|stance| stance.is_of(&actor.instance))
            .unwrap_or_else(|| Stance::of(&actor.instance));
        let surface = Arc::clone(&stance.surface);
        self.stance = Some(stance);
        Some(Arc::new(PaintSurface {
            figure,
            view_projection,
            eye,
            surface,
        }))
    }
}
