mod animation;
mod approval;
mod body;
mod constraint;
mod construction;
mod expectation;
mod expression;
mod garment;
mod gaze;
mod info;
mod license;
mod material;
mod outfit;
mod paint;
mod part;
mod pose;
mod shading;
mod skeleton;
mod swing;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub use animation::{Animation, AnimationChannel, AnimationTarget, Frames, KeyInterpolation};
pub use approval::Approval;
pub use body::{Body, BodyDefinition, BodyShape, ShapeBone, ShapeMorph};
pub use constraint::{
    Axes, Constraint, ConstraintSource, ConstraintStage, IkLimits, IkLink, ParentSource, Rule,
    WorldUp,
};
pub use construction::{Combination, Construction, Modifier, ModifierOperation};
pub use expectation::{
    Expectations, FaceKinds, IslandLimit, Overlap, Relation, Symmetry, UvExpectation,
};
pub use expression::{
    BoneBind, Expression, ExpressionBind, FacePanel, MaterialBind, MaterialOperation,
    MaterialProperty, MorphBind, Role, Suppression, TextureBind, Viseme,
};
pub use garment::{
    Closure, ClothPoint, Elastic, Fastener, Garment, Hold, HoldTo, NaturalShape, Opening,
};
pub use gaze::{Gaze, GazeBy, GazeRange};
pub use info::{Level, ModelInfo, ModelKind, Source};
pub use license::{Alteration, CommercialUse, Credit, License, Permissions, Wearers};
pub use material::{
    AlphaMode, Filtering, Image, ImageFormat, MatcapMode, Material, Materials, OutlineMode,
    Outlined, PbrShading, Shaded, TextureChannelUse, TextureSlot, TextureUse, ToonKind,
    ToonShading, UnlitShading, Wrapping,
};
pub use outfit::{Outfit, OutfitDefinition};
pub use paint::{
    ColorStop, Outline, Paint, PaintBlend, PaintNode, PaintView, PatternForm, StrokePoint,
    SurfaceMeasure,
};
pub use part::{Covers, MeshPlace, OwnView, Part, PartDefinition, PartMaterial};
pub use pose::{BoneTransform, Pose, PoseRole};
pub use rikka_model_core::{
    ColliderShape, Fabric, Feel, Holding, Profile, ProfileKey, Sliders, SwingKind, SwingLimit,
    SwingRange, Weave,
};
pub use skeleton::{Bone, BoneGroup, Collider, Handle, RestPose, Skeleton};
pub use swing::Swing;

use crate::key::Key;
use crate::reference::{ElementRef, Owner, PartRef};

/// Names besides the shown one, such as `en` for the English one.
pub type Names = BTreeMap<Key, String>;

/// A model with one body and any number of outfits, as kept in an `.rk3d` file.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub info: ModelInfo,
    pub poses: BTreeMap<Key, Pose>,
    pub approvals: Vec<Approval>,
    pub animations: BTreeMap<Key, Animation>,
    pub body: Body,
    pub outfits: BTreeMap<Key, Outfit>,
}

impl Document {
    /// A document with an empty body.
    #[must_use]
    pub fn new(info: ModelInfo) -> Document {
        Document {
            info,
            poses: BTreeMap::new(),
            approvals: Vec::new(),
            animations: BTreeMap::new(),
            body: Body::default(),
            outfits: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn part(&self, part: &PartRef) -> Option<&Part> {
        self.parts_of(&part.owner)?
            .get(&part.part)
            .map(AsRef::as_ref)
    }

    pub fn part_mut(&mut self, part: &PartRef) -> Option<&mut Part> {
        self.parts_mut(&part.owner)?
            .get_mut(&part.part)
            .map(Arc::make_mut)
    }

    #[must_use]
    pub fn parts_of(&self, owner: &Owner) -> Option<&BTreeMap<Key, Arc<Part>>> {
        match owner {
            Owner::Body => Some(&self.body.parts),
            Owner::Outfit(outfit) => Some(&self.outfits.get(outfit)?.parts),
        }
    }

    pub fn parts_mut(&mut self, owner: &Owner) -> Option<&mut BTreeMap<Key, Arc<Part>>> {
        match owner {
            Owner::Body => Some(&mut self.body.parts),
            Owner::Outfit(outfit) => Some(&mut self.outfits.get_mut(outfit)?.parts),
        }
    }

    pub(crate) fn insert_part(&mut self, place: &PartRef, part: Arc<Part>) {
        if let Some(parts) = self.parts_mut(&place.owner) {
            parts.insert(place.part.clone(), part);
        }
    }

    /// These parts and every part they require, however far away.
    #[must_use]
    pub fn with_requirements(&self, parts: impl IntoIterator<Item = PartRef>) -> BTreeSet<PartRef> {
        let mut found = BTreeSet::new();
        let mut waiting: Vec<PartRef> = parts.into_iter().collect();
        while let Some(place) = waiting.pop() {
            if let Some(part) = self.part(&place)
                && found.insert(place)
            {
                waiting.extend(part.definition.requires.iter().cloned());
            }
        }
        found
    }

    #[must_use]
    pub fn materials_of(&self, owner: &Owner) -> Option<&Materials> {
        match owner {
            Owner::Body => Some(&self.body.materials),
            Owner::Outfit(outfit) => Some(&self.outfits.get(outfit)?.materials),
        }
    }

    pub fn materials_mut(&mut self, owner: &Owner) -> Option<&mut Materials> {
        match owner {
            Owner::Body => Some(&mut self.body.materials),
            Owner::Outfit(outfit) => Some(&mut self.outfits.get_mut(outfit)?.materials),
        }
    }

    /// The material a full name such as `body#skin` stands for.
    #[must_use]
    pub fn material(&self, name: &ElementRef) -> Option<&Material> {
        let materials = self.materials_of(name.owner()?)?;
        materials.materials.get(&name.key)
    }

    pub fn material_mut(&mut self, name: &ElementRef) -> Option<&mut Material> {
        let materials = self.materials_mut(name.owner()?)?;
        materials.materials.get_mut(&name.key)
    }

    /// The image a full name stands for.
    #[must_use]
    pub fn image(&self, name: &ElementRef) -> Option<&Image> {
        self.materials_of(name.owner()?)?.images.get(&name.key)
    }

    pub fn image_mut(&mut self, name: &ElementRef) -> Option<&mut Image> {
        self.materials_mut(name.owner()?)?.images.get_mut(&name.key)
    }

    pub(crate) fn images_of(&self, material: &ElementRef) -> impl Iterator<Item = ElementRef> {
        let held = self.material(material);
        held.into_iter()
            .flat_map(Material::images)
            .map(|image| image.resolved(&material.scope))
    }

    /// Every part that has a slot for a material, worn or not.
    pub fn parts_showing<'a>(
        &'a self,
        material: &'a ElementRef,
    ) -> impl Iterator<Item = (PartRef, &'a Part)> + 'a {
        self.parts()
            .filter(|(place, part)| part.slots_showing(place, material).contains(&true))
    }

    /// The body, then every outfit in the order of its key.
    pub fn owners(&self) -> impl Iterator<Item = Owner> + '_ {
        std::iter::once(Owner::Body).chain(self.outfits.keys().cloned().map(Owner::Outfit))
    }

    /// Every part of the file, worn or not.
    pub fn parts(&self) -> impl Iterator<Item = (PartRef, &Part)> + '_ {
        self.body
            .parts
            .iter()
            .map(|(key, part)| (PartRef::new(Owner::Body, key.clone()), part.as_ref()))
            .chain(self.outfits.iter().flat_map(|(outfit, held)| {
                held.parts.iter().map(move |(key, part)| {
                    (
                        PartRef::new(Owner::Outfit(outfit.clone()), key.clone()),
                        part.as_ref(),
                    )
                })
            }))
    }
}
