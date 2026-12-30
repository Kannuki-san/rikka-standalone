use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::fs::File;
use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;

use rikka_strict_zip::{Limits, Recovered};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::encode::FORMAT;
use super::files::{AnimationFile, MaterialsFile, ModelFile, PartFile};
use super::layout::{self, Place};
use super::shared::{self, Supply};
use crate::array::{Array, Element};
use crate::digest::{Digest, ModelId};
use crate::document::{
    Animation, Document, Frames, ImageFormat, Material, Materials, MeshPlace, ModelInfo, ModelKind,
    Outfit, Part,
};
use crate::error::{Error, Result};
use crate::json;
use crate::key::Key;
use crate::mesh::{self, ArrayReader, Mesh, MeshHeader};
use crate::reference::{Owner, PartRef, Scope};
use crate::validate::Index;
use crate::visit::{self, ElementKind, Reference};

/// What became of an entry of a damaged file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Condition {
    /// The bytes have the hash the model lists.
    Verified,
    /// The bytes have their checksum, but no list of hashes is left to compare them with or it
    /// says something else.
    Unverified,
    Lost,
}

/// What is left of a damaged file. It is not a document until [`Salvaged::rebuild`] has
/// dropped everything that depends on what is lost.
#[derive(Clone, Debug)]
pub struct Salvaged {
    conditions: BTreeMap<String, Condition>,
    contents: BTreeMap<String, Vec<u8>>,
    info: Option<ModelInfo>,
}

impl Salvaged {
    /// Reads whatever a damaged file still holds.
    pub fn open(path: impl AsRef<Path>) -> Result<Salvaged> {
        let path = path.as_ref();
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| {
                let mut file = file.take(Limits::FORMAT.max_file_bytes);
                file.read_to_end(&mut bytes)
            })
            .map_err(|source| Error::Read {
                path: path.to_path_buf(),
                source,
            })?;
        Ok(Salvaged::from_bytes(&bytes))
    }

    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Salvaged {
        let Recovered { mut intact, lost } = rikka_strict_zip::salvage(bytes, &Limits::FORMAT);
        intact.remove(rikka_strict_zip::MEDIA_TYPE_ENTRY);
        let model: Option<ModelFile> = intact
            .remove(layout::MODEL)
            .and_then(|bytes| FORMAT.decode(&bytes).ok());
        let listed = model
            .as_ref()
            .map(|model| model.entries.clone())
            .unwrap_or_default();
        let conditions = intact
            .iter()
            .map(|(name, bytes)| {
                let is_verified = listed.get(name) == Some(&Digest::from_bytes(bytes));
                let condition = match is_verified {
                    true => Condition::Verified,
                    false => Condition::Unverified,
                };
                (name.clone(), condition)
            })
            .chain(
                listed
                    .keys()
                    .chain(&lost)
                    .filter(|name| !intact.contains_key(*name))
                    .map(|name| (name.clone(), Condition::Lost)),
            )
            .chain(
                model
                    .is_none()
                    .then(|| (layout::MODEL.to_owned(), Condition::Lost)),
            )
            .collect();
        Salvaged {
            conditions,
            contents: intact,
            info: model.map(|model| model.model),
        }
    }

    /// The condition of every entry that is there or should be.
    #[must_use]
    pub fn conditions(&self) -> &BTreeMap<String, Condition> {
        &self.conditions
    }

    /// Builds a document from what is left and names what had to be dropped.
    pub fn rebuild(self) -> Result<(Document, Vec<String>)> {
        let has_document = self.contents.keys().any(|name| layout::is_document(name));
        if self.info.is_none() && !has_document {
            return Err(Error::NothingLeft);
        }
        let dropped = self
            .conditions
            .iter()
            .filter(|(_, condition)| **condition == Condition::Lost)
            .map(|(name, _)| name.clone())
            .collect();
        let info = match self.info {
            Some(info) => info,
            None => ModelInfo::new(
                ModelId::random()
                    .map_err(|error| Error::entry(layout::MODEL, error.to_string()))?,
                ModelKind::Character,
                "",
            ),
        };
        let mut remains = Remains {
            contents: self.contents,
            dropped,
        };
        let mut document = remains.document(info);
        let mut dropped = remains.dropped;
        dropped.extend(remains.contents.into_keys());
        prune(&mut document, &mut dropped);
        dropped.sort_unstable();
        dropped.dedup();
        document.require_valid()?;
        Ok((document, dropped))
    }
}

struct Remains {
    contents: BTreeMap<String, Vec<u8>>,
    dropped: Vec<String>,
}

impl Supply for Remains {
    type Error = Infallible;

    fn paths(&self) -> Vec<String> {
        self.contents.keys().cloned().collect()
    }

    fn take<T: DeserializeOwned + Serialize>(
        &mut self,
        path: &str,
    ) -> Result<Option<T>, Infallible> {
        Ok(self.contents.remove(path).and_then(|bytes| {
            json::decode(&bytes)
                .inspect_err(|_| self.dropped.push(path.to_owned()))
                .ok()
        }))
    }

    fn needed<T: DeserializeOwned + Serialize + Default>(
        &mut self,
        path: &str,
    ) -> Result<T, Infallible> {
        self.take(path).map(Option::unwrap_or_default)
    }
}

impl Remains {
    fn drop_folder(&mut self, folder: &str) {
        self.contents.retain(|name, _| !name.starts_with(folder));
    }

    fn document(&mut self, info: ModelInfo) -> Document {
        let Ok(mut document) = shared::take_all(info, self);
        for name in self.paths() {
            match layout::place(&name) {
                Some(Place::Animation(key)) => {
                    let Ok(file) = self.take::<AnimationFile>(&name);
                    match file.and_then(|file| self.animation(&key, file)) {
                        Some(animation) => {
                            document.animations.insert(key, animation);
                        }
                        None => self.drop_folder(name.trim_end_matches("animation.json")),
                    }
                }
                Some(Place::Part(place)) => {
                    if let Owner::Outfit(outfit) = &place.owner
                        && !document.outfits.contains_key(outfit)
                    {
                        document.outfits.insert(outfit.clone(), Outfit::default());
                    }
                    let Ok(file) = self.take::<PartFile>(&name);
                    match file.and_then(|file| self.part(&place, file)) {
                        Some(part) => document.insert_part(&place, Arc::new(part)),
                        None => {
                            self.drop_folder(name.trim_end_matches("part.json"));
                            self.dropped.push(name);
                        }
                    }
                }
                Some(Place::Outfit(_)) | None => {}
            }
        }
        for owner in document.owners().collect::<Vec<_>>() {
            let materials = self.materials(&owner);
            if let Some(held) = document.materials_mut(&owner) {
                *held = materials;
            }
        }
        document
    }

    fn animation(&mut self, key: &Key, file: AnimationFile) -> Option<Animation> {
        let path = layout::animation(key);
        let had_channels = !file.channels.is_empty();
        let Ok(mut animation) = file.with_frames(|channel| {
            let times = layout::frame_times(key, &channel.key);
            let values = layout::frame_values(key, &channel.key);
            let frames = Frames {
                times: array(&mut self.contents, &times, channel.frames).unwrap_or_default(),
                values: array(&mut self.contents, &values, channel.values()).unwrap_or_default(),
            };
            Ok::<_, Infallible>(frames)
        });
        animation.channels.retain(|channel| {
            let is_sound = channel.frames.fit(&channel.target, channel.interpolation);
            if !is_sound {
                self.dropped.push(format!("{path} {}", channel.key));
                self.drop_folder(&layout::channel_folder(key, &channel.key));
            }
            is_sound
        });
        (!had_channels || !animation.channels.is_empty()).then_some(animation)
    }

    fn mesh(&mut self, place: &PartRef, at: MeshPlace, header: MeshHeader) -> Option<Mesh> {
        let mut arrays = RemainingArrays {
            contents: &mut self.contents,
            place,
            mesh: &at,
        };
        let is_sound = |mesh: &Mesh| {
            let mut sound = true;
            mesh::check_names(mesh, &mut |_, _| sound = false);
            mesh::check(mesh, &mut |_, _| sound = false);
            sound
        };
        let mesh = header.read(&mut arrays).ok().filter(is_sound);
        if mesh.is_none() && at != MeshPlace::Shown {
            let folder = layout::mesh_folder(place, &at);
            self.drop_folder(&folder);
            self.dropped.push(folder);
        }
        mesh
    }

    fn part(&mut self, place: &PartRef, file: PartFile) -> Option<Part> {
        let mesh = self.mesh(place, MeshPlace::Shown, file.mesh)?;
        let construction = file.construction.and_then(|construction| {
            let cage = self.mesh(place, MeshPlace::Cage, construction.cage.clone())?;
            Some(construction.with_cage(cage))
        });
        let mut levels = BTreeMap::new();
        for (level, header) in file.levels {
            if let Some(mesh) = self.mesh(place, MeshPlace::Level(level.clone()), header) {
                levels.insert(level, mesh);
            }
        }
        Some(Part {
            definition: file.part,
            mesh,
            construction,
            levels,
        })
    }

    fn materials(&mut self, owner: &Owner) -> Materials {
        let Ok(Some(file)) = self.take::<MaterialsFile>(&layout::materials(owner)) else {
            return Materials::default();
        };
        let mut materials = file.outline();
        materials.images.retain(|key, image| {
            let path = layout::image(owner, key, image.format);
            let Some(bytes) = self.contents.remove(&path) else {
                return false;
            };
            let is_sound = ImageFormat::detect(&bytes) == Some(image.format);
            if !is_sound {
                self.dropped.push(path);
            }
            image.bytes = bytes.into();
            is_sound
        });
        materials
    }
}

fn array<T: Element>(
    contents: &mut BTreeMap<String, Vec<u8>>,
    name: &str,
    count: u32,
) -> Option<Array<T>> {
    if count == 0 {
        return Some(Array::new());
    }
    let bytes = contents.remove(name)?;
    let is_whole = bytes.len() as u64 == u64::from(count) * size_of::<T>() as u64;
    is_whole
        .then(|| Array::from_bytes(&bytes, Digest::from_bytes(&bytes)))
        .flatten()
}

struct RemainingArrays<'a> {
    contents: &'a mut BTreeMap<String, Vec<u8>>,
    place: &'a PartRef,
    mesh: &'a MeshPlace,
}

impl ArrayReader for RemainingArrays<'_> {
    type Error = ();

    fn read<T: Element>(&mut self, name: &str, count: u32) -> Result<Array<T>, ()> {
        let name = layout::array(self.place, self.mesh, name);
        array(self.contents, &name, count).ok_or(())
    }

    fn mismatch(&self) {}
}

pub(crate) fn prune(document: &mut Document, dropped: &mut Vec<String>) {
    stand_in_materials(document);
    loop {
        let index = Index::new(document);
        let mut removed = false;
        visit::visit(document, &mut |site, reference| {
            let is_kept = index.resolves(&site.home, &reference);
            if !is_kept {
                removed = true;
                dropped.push(match site.subject.is_empty() {
                    true => site.document.clone(),
                    false => format!("{} {}", site.document, site.subject),
                });
            }
            is_kept
        });
        if !removed {
            return;
        }
    }
}

fn stand_in_materials(document: &mut Document) {
    let mut wanted: BTreeSet<(Owner, Key)> = BTreeSet::new();
    let index = Index::new(document);
    visit::visit(&mut document.clone(), &mut |site, reference| {
        if let (Scope::Part(_), Reference::Element(ElementKind::Material, material)) =
            (&site.home, &reference)
            && let Scope::Owner(owner) = &material.scope
            && !index.holds(ElementKind::Material, material)
        {
            wanted.insert((owner.clone(), material.key.clone()));
        }
        true
    });
    for (owner, key) in wanted {
        if let Some(held) = document.materials_mut(&owner) {
            let material = Material::new(key.as_str());
            held.materials.insert(key, material);
        }
    }
}
