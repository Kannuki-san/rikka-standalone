mod animation;
mod bodies;
mod cloth;
mod faces;
mod geometry;
mod material;
mod outfit;
mod parts;
mod patches;
mod pmx;
mod pose;
mod rig;
mod shared;
mod unity;
mod vrm;

use std::collections::BTreeMap;
use std::fs::File;
use std::sync::Arc;

use rikka_humanoid::Anatomy;
use rikka_mmd::Pmx;
use rikka_model_core::{
    HumanBone, Import, ImportOptions, Limits, MaterialId, Model, ModelFile, NodeId, PartSlot,
    Progress, Registry, Warning,
};
use rikka_physics_tailor::ClothSettings;
use rikka_rk3d::{
    Digest, Document, ElementRef, Hasher, Key, KeyMaker, ModelId, ModelInfo, ModelKind,
    NaturalShape, Outfit, OutfitDefinition, Owner, Part, PartRef, PoseRole, Rights, Source,
};
use rikka_types::CancelToken;
use rikka_vrm::Vrm;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::{Error, Result};
use cloth::Cloth;
use geometry::MorphPlace;
use patches::Patches;
use rig::Bones;

pub use outfit::{Added, add_outfit};

const FIRST_OUTFIT: &str = "default";
const FIRST_OUTFIT_NAME: &str = "Default";

/// How a model becomes a document.
#[derive(Clone, Debug)]
#[must_use]
pub struct FromModel {
    name: String,
    kind: Option<ModelKind>,
    source: Option<(String, Digest)>,
    member: Option<String>,
    cloth_settings: ClothSettings,
}

impl FromModel {
    /// The name is for the outfit, and for the model when the model names itself nowhere.
    pub fn new(name: impl Into<String>) -> FromModel {
        FromModel {
            name: name.into(),
            kind: None,
            source: None,
            member: None,
            cloth_settings: ClothSettings::new(),
        }
    }

    /// Says what the model is instead of judging by its skeleton.
    pub fn kind(mut self, kind: ModelKind) -> FromModel {
        self.kind = Some(kind);
        self
    }

    /// Names the file the model was read from. Converting the same file again gives the same
    /// ids.
    pub fn source(mut self, name: impl Into<String>, sha256: Digest) -> FromModel {
        self.source = Some((name.into(), sha256));
        self
    }

    /// Tells the model from the others of the same file, which get other ids.
    pub fn member(mut self, member: impl Into<String>) -> FromModel {
        self.member = Some(member.into());
        self
    }

    /// Takes what a person set on the clothes of the model over what is recognized.
    pub fn cloth_settings(mut self, cloth_settings: ClothSettings) -> FromModel {
        self.cloth_settings = cloth_settings;
        self
    }
}

/// A document made from a model, and what could not be kept.
#[derive(Clone, Debug)]
pub struct Converted {
    pub document: Document,
    pub warnings: Vec<Warning>,
}

/// Reads a model file with everything a document can keep.
#[derive(Debug)]
#[must_use]
pub struct FromFile {
    file: ModelFile,
    import: Import,
    cloth_settings: ClothSettings,
}

impl FromFile {
    pub fn new(file: &ModelFile, registry: Arc<Registry>) -> FromFile {
        let limits = Limits {
            max_file_bytes: u64::from(u32::MAX),
            max_resource_bytes: u64::from(u32::MAX),
            max_total_bytes: 2 * u64::from(u32::MAX),
            ..Limits::default()
        };
        let options = ImportOptions::new().detailed(true).limits(limits);
        FromFile {
            file: file.clone(),
            import: Import::file(file, registry).options(options),
            cloth_settings: ClothSettings::new(),
        }
    }

    /// Does what [`FromModel::cloth_settings`] does.
    pub fn cloth_settings(mut self, cloth_settings: ClothSettings) -> FromFile {
        self.cloth_settings = cloth_settings;
        self
    }

    pub fn cancel(mut self, cancel: CancelToken) -> FromFile {
        self.import = self.import.cancel(cancel);
        self
    }

    pub fn progress(mut self, progress: impl Fn(Progress) + Send + Sync + 'static) -> FromFile {
        self.import = self.import.progress(progress);
        self
    }

    /// Makes a document as [`from_model`] does.
    pub fn convert(self) -> Result<Converted> {
        let name = self.file.stem();
        let (model, options) = self.read(&name)?;
        from_model(&model, &options)
    }

    /// Adds the clothes to a document as [`add_outfit`] does.
    pub fn add_outfit(self, document: &mut Document, name: &str) -> Result<Added> {
        let (model, options) = self.read(name)?;
        add_outfit(document, &model, &options)
    }

    fn read(self, name: &str) -> Result<(Model, FromModel)> {
        let FromFile {
            file,
            import,
            cloth_settings,
        } = self;
        let sha256 = File::open(file.path())
            .and_then(Digest::from_reader)
            .map_err(rikka_model_core::Error::from)?;
        let model = import.run()?;
        let options = FromModel::new(name)
            .source(file.file_name(), sha256)
            .cloth_settings(cloth_settings);
        let options = match file.member() {
            Some(member) => options.member(member),
            None => options,
        };
        Ok((model, options))
    }
}

/// Makes a document of one body from a model in metres with y up, as importers hand them out.
/// The clothes it recognizes become the first outfit.
pub fn from_model(model: &Model, options: &FromModel) -> Result<Converted> {
    let warnings = model.warnings.clone();
    if !model.meshes.iter().any(|mesh| !mesh.vertices.is_empty()) {
        return Err(Error::NoMesh);
    }
    let anatomy = Anatomy::recognize(model);
    let is_figure = anatomy.humanoid().bone(HumanBone::Hips).is_some()
        && anatomy.humanoid().bone(HumanBone::Head).is_some();
    let kind = options.kind.unwrap_or(match is_figure {
        true => ModelKind::Character,
        false => ModelKind::Prop,
    });
    let seed = match &options.source {
        Some((_, digest)) => Hasher::new().field(&digest.0),
        None => {
            let random = ModelId::random().map_err(rikka_rk3d::EditError::from)?;
            Hasher::new().field(&random.0)
        }
    };
    let seed = match &options.member {
        Some(member) => seed.field(member.as_bytes()),
        None => seed,
    };
    let mut info = ModelInfo::new(
        ModelId::derived(seed.clone()),
        kind,
        name_of(model).unwrap_or_else(|| options.name.clone()),
    );
    if let Some((name, sha256)) = &options.source {
        info.sources.push(Source::File {
            name: name.clone(),
            sha256: *sha256,
        });
    }
    let (patches, cloth) = match kind {
        ModelKind::Character => {
            let mut patches = Patches::guess(model);
            let cloth = Cloth::find(model, &anatomy, &mut patches, &options.cloth_settings);
            (patches, cloth)
        }
        ModelKind::Prop => (Patches::of_prop(model), Cloth::default()),
    };
    let mut reading = Reading {
        model,
        seed,
        kind,
        patches,
        bones: Bones::new(model, &anatomy, &cloth.spared),
        flesh: anatomy
            .swings()
            .iter()
            .filter(|swing| swing.is_flesh())
            .map(|swing| swing.root())
            .collect(),
        cloth,
        document: Document::new(info),
        parts: BTreeMap::new(),
        pulls: BTreeMap::new(),
        materials: FxHashMap::default(),
        morphs: FxHashMap::default(),
        nodes: FxHashMap::default(),
        expressions: KeyMaker::new(),
        warnings,
    };
    reading.run()?;
    let Reading {
        document,
        mut warnings,
        ..
    } = reading;
    let report = document.validate();
    if !report.is_empty() {
        return Err(rikka_rk3d::Error::Invalid(report).into());
    }
    warnings.dedup();
    Ok(Converted { document, warnings })
}

fn name_of(model: &Model) -> Option<String> {
    let vrm = model
        .extensions
        .get::<Vrm>()
        .map(|vrm| vrm.meta.name.trim());
    let pmx = model.extensions.get::<Pmx>().map(|pmx| pmx.name.trim());
    vrm.or(pmx)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

struct Reading<'m> {
    model: &'m Model,
    seed: Hasher,
    kind: ModelKind,
    patches: Patches,
    bones: Bones,
    flesh: FxHashSet<NodeId>,
    cloth: Cloth,
    document: Document,
    parts: BTreeMap<PartRef, Part>,
    pulls: BTreeMap<PartRef, Vec<f32>>,
    materials: FxHashMap<MaterialId, ElementRef>,
    morphs: FxHashMap<(NodeId, u32), Vec<MorphPlace>>,
    nodes: FxHashMap<NodeId, Vec<PartRef>>,
    expressions: KeyMaker,
    warnings: Vec<Warning>,
}

impl Reading<'_> {
    fn run(&mut self) -> Result<()> {
        for warning in std::mem::take(&mut self.bones.warnings) {
            self.warnings.push(Warning::Repaired(warning));
        }
        self.read_parts();
        if self.parts.is_empty() {
            return Err(Error::NoMesh);
        }
        self.read_materials();
        self.read_skeleton();
        self.read_vrm();
        self.read_pmx();
        self.read_unity();
        self.read_rights();
        self.read_faces();
        self.read_animations();
        self.settle();
        self.read_poses();
        self.lower_sleeves();
        if !self.model.cameras.is_empty() || !self.model.lights.is_empty() {
            self.lose("cameras and lights are not kept");
        }
        Ok(())
    }

    fn read_rights(&mut self) {
        if let Some(Rights { authors, license }) = self.model.extensions.get::<Rights>() {
            self.document.info.authors.clone_from(authors);
            self.document.info.license.clone_from(license);
        }
    }

    fn lower_sleeves(&mut self) {
        let hanging = self.document.poses.iter();
        let Some(hanging) = hanging
            .filter(|(_, pose)| pose.role == Some(PoseRole::APose))
            .map(|(key, _)| key.clone())
            .next()
        else {
            return;
        };
        let arms: Vec<ElementRef> = [HumanBone::LeftUpperArm, HumanBone::RightUpperArm]
            .into_iter()
            .filter_map(|arm| Some(self.bones.place(self.bones.find(arm)?)))
            .collect();
        let parts = self.document.outfits.values_mut();
        for part in parts.flat_map(|outfit| outfit.parts.values_mut()) {
            let has_sleeves = part.mesh.weights.as_ref().is_some_and(|weights| {
                let mut joints = weights.joints.iter();
                joints.any(|joint| arms.contains(joint))
            });
            if has_sleeves && part.definition.garment.is_some() {
                let part = Arc::make_mut(part);
                if let Some(garment) = &mut part.definition.garment {
                    garment.natural = NaturalShape::Posed {
                        pose: hanging.clone(),
                    };
                }
            }
        }
    }

    fn lose(&mut self, what: impl Into<String>) {
        self.warnings.push(Warning::Unsupported(what.into()));
    }

    fn settle(&mut self) {
        let mut outfit = Outfit {
            definition: OutfitDefinition::new(FIRST_OUTFIT_NAME),
            ..Outfit::default()
        };
        let hidden: Vec<PartRef> = self
            .nodes
            .iter()
            .filter(|(node, _)| self.model.node(**node).hidden)
            .flat_map(|(_, parts)| parts.iter().cloned())
            .collect();
        for (place, part) in std::mem::take(&mut self.parts) {
            let is_worn = !hidden.contains(&place);
            let part_key = place.part.clone();
            match place.owner {
                Owner::Body => {
                    if is_worn {
                        self.document.body.definition.wear.insert(place);
                    }
                    self.document.body.parts.insert(part_key, Arc::new(part));
                }
                Owner::Outfit(_) => {
                    if is_worn {
                        outfit.definition.wear.insert(place);
                    }
                    outfit.parts.insert(part_key, Arc::new(part));
                }
            }
        }
        if !outfit.parts.is_empty() {
            let key = first_outfit();
            outfit.materials = self
                .document
                .outfits
                .remove(&key)
                .map(|held| held.materials)
                .unwrap_or_default();
            self.document.info.default_outfit = Some(key.clone());
            self.document.outfits.insert(key, outfit);
        } else {
            self.document.outfits.clear();
        }
    }

    fn main_part(&self) -> Option<PartRef> {
        self.parts
            .iter()
            .max_by_key(|(place, part)| {
                (
                    place.owner == Owner::Body,
                    part.definition.slot == PartSlot::Body,
                    part.mesh.point_count(),
                )
            })
            .map(|(place, _)| place.clone())
    }
}

fn first_outfit() -> Key {
    Key::new(FIRST_OUTFIT).expect("the name is a key")
}
