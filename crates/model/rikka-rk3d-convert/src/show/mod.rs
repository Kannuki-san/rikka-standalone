mod animation;
mod expressions;
mod garments;
mod material;
mod mesh;
mod morphs;
mod puppet;
mod rig;
mod swings;

use std::collections::{BTreeMap, BTreeSet};

use rikka_model_core::{
    Image, ImageId, MaterialId, Model, ModelBuilder, Node, NodeId, Skin, SkinId, Warning,
};
use rikka_rk3d::{Document, ElementRef, Key, Notice, PartRef, Resolved, Rights, Rule};
use rustc_hash::FxHashMap;

use crate::error::Result;
use garments::Placed;
use mesh::Shown;
use rig::Rig;

/// The name models read from `.rk3d` files carry as their importer.
pub const IMPORTER: &str = "RK3D";

/// Turns what one outfit shows into a model that moves. What it cannot show is in its warnings,
/// and parts that only the figure itself sees are left out. The model carries the [`Rights`] of
/// everything it shows.
pub fn to_model(document: &Document, outfit: Option<&Key>) -> Result<Model> {
    to_model_without(document, outfit, &BTreeSet::new())
}

/// Like [`to_model`], with some optional parts taken off.
pub fn to_model_without(
    document: &Document,
    outfit: Option<&Key>,
    taken_off: &BTreeSet<PartRef>,
) -> Result<Model> {
    let resolved = document.resolve_without(outfit, taken_off)?;
    Ok(Scene::new(document, resolved).build()?.model)
}

/// A model, and what became of the document in it.
#[derive(Clone, Debug)]
pub struct ShownModel {
    pub model: Model,
    /// The node of every bone.
    pub bones: BTreeMap<ElementRef, NodeId>,
    /// The point of its mesh that every vertex of a part comes from, for the parts that are
    /// cloth.
    pub points: BTreeMap<PartRef, Vec<u32>>,
}

/// Like [`to_model`], and tells which node every bone became.
pub fn show(document: &Document, outfit: Option<&Key>) -> Result<ShownModel> {
    Scene::new(document, document.resolve(outfit)?).build()
}

struct Scene<'a> {
    document: &'a Document,
    rights: Rights,
    resolved: Resolved,
    is_puppet: bool,
    rig: Rig<'a>,
    builder: ModelBuilder,
    root: NodeId,
    bones: Vec<NodeId>,
    shown: BTreeMap<PartRef, Shown>,
    cloth: Vec<Placed>,
    materials: BTreeMap<ElementRef, MaterialId>,
    images: FxHashMap<ElementRef, ImageId>,
    points: BTreeMap<PartRef, Vec<u32>>,
    warnings: Vec<Warning>,
}

impl<'a> Scene<'a> {
    fn new(document: &'a Document, resolved: Resolved) -> Scene<'a> {
        let warnings = resolved
            .notices
            .iter()
            .filter(|notice| !matches!(notice, Notice::CoversNothing { .. }))
            .map(|notice| Warning::Repaired(notice.to_string()))
            .collect();
        let is_puppet = moves_like_a_puppet(document);
        let mut rig = Rig::new(document, &resolved);
        rig.shape(&resolved.shapes);
        if is_puppet {
            rig.straighten();
        }
        let mut builder = ModelBuilder::new()
            .importer(IMPORTER)
            .generator(document.info.name.clone());
        let root = builder.add_node(Node::new(document.info.name.clone()));
        Scene {
            document,
            rights: document.rights(&resolved),
            resolved,
            is_puppet,
            rig,
            builder,
            root,
            bones: Vec::new(),
            shown: BTreeMap::new(),
            cloth: Vec::new(),
            materials: BTreeMap::new(),
            images: FxHashMap::default(),
            points: BTreeMap::new(),
            warnings,
        }
    }

    fn build(mut self) -> Result<ShownModel> {
        self.add_bones();
        self.add_materials();
        match self.is_puppet {
            true => self.add_puppet()?,
            false => {
                let skin = self.add_skin();
                self.add_meshes(skin);
                self.add_avatar();
            }
        }
        self.add_swings();
        self.add_garments();
        self.add_animations();
        self.lift();
        for warning in self.warnings {
            self.builder.warn(warning);
        }
        self.builder.extend_with(self.rights);
        let bones = (0..self.rig.len())
            .map(|index| (self.rig.place(index).clone(), self.bones[index]))
            .collect();
        Ok(ShownModel {
            model: self.builder.finish()?,
            bones,
            points: self.points,
        })
    }

    fn lose(&mut self, what: impl Into<String>) {
        let warning = Warning::Unsupported(what.into());
        if !self.warnings.contains(&warning) {
            self.warnings.push(warning);
        }
    }

    fn add_bones(&mut self) {
        for index in 0..self.rig.len() {
            let parent = match self.rig.parent(index) {
                Some(parent) => self.bones[parent],
                None => self.root,
            };
            let mut node =
                Node::new(self.rig.bone(index).name.clone()).transform(self.rig.local(index));
            node.parent = Some(parent);
            self.bones.push(self.builder.add_node(node));
        }
    }

    fn add_skin(&mut self) -> Option<SkinId> {
        (!self.bones.is_empty()).then(|| {
            self.builder.add_skin(Skin {
                joints: self.bones.clone(),
                inverse_bind: (0..self.rig.len())
                    .map(|index| self.rig.rest(index).inverse())
                    .collect(),
                skeleton: Some(self.root),
                ..Skin::new(self.document.info.name.clone())
            })
        })
    }

    fn bone(&self, bone: &ElementRef) -> Option<NodeId> {
        self.rig.index(bone).map(|index| self.bones[index])
    }

    fn lift(&mut self) {
        let height = self.resolved.floor_offset;
        if height != 0.0 {
            let root = &mut self.builder.model_mut().nodes[self.root.index()];
            root.transform.translation.y += height;
        }
    }

    fn image(&mut self, image: &ElementRef) -> Option<ImageId> {
        if let Some(&id) = self.images.get(image) {
            return Some(id);
        }
        let rikka_rk3d::Scope::Owner(owner) = &image.scope else {
            return None;
        };
        let source = self.document.materials_of(owner)?.images.get(&image.key)?;
        let extension = source.format.extension();
        let stem = match source.name.is_empty() {
            true => image.key.as_str(),
            false => source.name.as_str(),
        };
        let taken = |name: &str| {
            let held = &self.builder.model().images;
            held.iter().any(|image| image.name == name)
        };
        let mut name = with_extension(stem, extension);
        if taken(&name) {
            name = with_extension(&format!("{}-{}", owner.as_str(), image.key), extension);
        }
        let id = self
            .builder
            .add_image(Image::new(name, std::sync::Arc::clone(&source.bytes)));
        self.images.insert(image.clone(), id);
        Some(id)
    }
}

fn with_extension(name: &str, extension: &str) -> String {
    match rikka_model_core::path::has_extension(name, &[extension]) {
        true => name.to_owned(),
        false => format!("{name}.{extension}"),
    }
}

fn moves_like_a_puppet(document: &Document) -> bool {
    let parts = document.parts();
    document
        .body
        .skeleton
        .constraints
        .iter()
        .chain(parts.flat_map(|(_, part)| &part.definition.constraints))
        .any(|constraint| matches!(constraint.rule, Rule::Ik { .. } | Rule::Grant { .. }))
}
