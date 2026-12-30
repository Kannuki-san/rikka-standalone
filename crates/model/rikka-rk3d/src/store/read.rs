use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use rikka_strict_zip::{Archive, Entry, Limits, Method, Source};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::encode::FORMAT;
use super::files::{AnimationFile, MaterialsFile, ModelFile, PartFile};
use super::layout::{self, Place};
use super::shared::{self, Supply};
use super::{Loaded, MEDIA_TYPE};
use crate::PARALLEL;
use crate::array::{Array, Element};
use crate::digest::Digest;
use crate::document::{Document, Frames, MeshPlace, ModelInfo, Part};
use crate::error::{Error, Result};
use crate::json;
use crate::key::Key;
use crate::mesh::{ArrayReader, MeshHeader};
use crate::reference::{ElementRef, Owner, PartRef};

const VERIFIED_AT_ONCE: usize = 256;

/// An open file whose container and documents were checked, and everything they say about the
/// model. Numbers and images are read, and checked, on demand.
#[derive(Debug)]
pub struct Reader<S = File> {
    archive: Archive<S>,
    entries: BTreeMap<String, Digest>,
    fingerprint: Digest,
    outline: Outline,
}

#[derive(Debug)]
struct Outline {
    document: Document,
    parts: BTreeMap<PartRef, PartFile>,
    animations: BTreeMap<Key, AnimationFile>,
}

struct Wanted {
    parts: BTreeMap<PartRef, PartFile>,
    images: BTreeSet<(Owner, Key)>,
}

/// A document that holds only what one outfit shows: the parts it wears and what those require,
/// with their finished meshes but neither cages nor lighter versions. It can be shown, not saved.
#[derive(Clone, Debug)]
pub struct PartialDocument(Document);

impl PartialDocument {
    #[must_use]
    pub fn document(&self) -> &Document {
        &self.0
    }
}

impl Reader<File> {
    pub fn open(path: impl AsRef<Path>) -> Result<Reader<File>> {
        Reader::open_unchecked(path.as_ref())?.checked()
    }

    pub(super) fn open_unchecked(path: &Path) -> Result<Reader<File>> {
        let file = File::open(path).map_err(|source| Error::Read {
            path: path.to_path_buf(),
            source,
        })?;
        Reader::unchecked(file)
    }
}

impl<S: Source> Reader<S> {
    pub fn from_source(source: S) -> Result<Reader<S>> {
        Reader::unchecked(source)?.checked()
    }

    fn checked(self) -> Result<Reader<S>> {
        self.outline.document.require_sound_definitions()?;
        Ok(self)
    }

    fn unchecked(source: S) -> Result<Reader<S>> {
        let archive = Archive::open(source, MEDIA_TYPE, &Limits::FORMAT)?;
        let model = read_entry(&archive, layout::MODEL, archive.entry(layout::MODEL))?;
        let fingerprint = Digest::from_bytes(&model);
        let file: ModelFile = FORMAT.decode(&model)?;
        let expected = json::encode(&FORMAT.envelope(&file))
            .map_err(json::JsonError::from)
            .and_then(|expected| json::require_canonical(&model, &expected));
        expected.map_err(|source| Error::Json {
            entry: layout::MODEL.to_owned(),
            source,
        })?;
        check_listing(&archive, &file.entries)?;
        let mut documents = Documents::read(&archive, &file.entries)?;
        let outline = documents.outline(file.model)?;
        documents.finish()?;
        Ok(Reader {
            archive,
            entries: file.entries,
            fingerprint,
            outline,
        })
    }

    #[must_use]
    pub fn fingerprint(&self) -> Digest {
        self.fingerprint
    }

    #[must_use]
    pub fn info(&self) -> &ModelInfo {
        &self.outline.document.info
    }

    /// The names of the outfits by their keys.
    pub fn outfits(&self) -> impl Iterator<Item = (&Key, &str)> {
        self.outline
            .document
            .outfits
            .iter()
            .map(|(key, outfit)| (key, outfit.definition.name.as_str()))
    }

    /// Reads and checks the whole document.
    pub fn read(&self) -> Result<Loaded> {
        let wanted = Wanted {
            parts: self.outline.parts.clone(),
            images: self.every_image(),
        };
        let mut contents = Contents::read(self, &wanted)?;
        let document = self.assemble(&mut contents, &wanted)?;
        if let Some(name) = self
            .entries
            .keys()
            .find(|name| !name.ends_with(layout::JSON) && !contents.used.contains(*name))
        {
            return Err(Error::entry(name, "belongs to nothing in the model"));
        }
        document.require_sound_contents()?;
        Ok(Loaded {
            document,
            fingerprint: self.fingerprint,
        })
    }

    /// Reads and checks only the parts one outfit wears or requires and the images it shows, or
    /// the bare body without one.
    pub fn read_outfit(&self, outfit: Option<&Key>) -> Result<PartialDocument> {
        let outline = &self.outline.document;
        let resolved = outline.resolve(outfit)?;
        let materials: BTreeSet<ElementRef> = resolved
            .parts
            .values()
            .flat_map(|worn| worn.materials.values().cloned())
            .collect();
        let parts = outline.with_requirements(resolved.parts.keys().cloned());
        let wanted = Wanted {
            parts: parts
                .into_iter()
                .map(|part| {
                    let file = self.outline.parts[&part].clone().shown();
                    (part, file)
                })
                .collect(),
            images: materials
                .iter()
                .flat_map(|material| outline.images_of(material))
                .filter_map(|image| Some((image.owner()?.clone(), image.key)))
                .collect(),
        };
        let mut contents = Contents::read(self, &wanted)?;
        let document = self.assemble(&mut contents, &wanted)?;
        document.require_sound_contents()?;
        Ok(PartialDocument(document))
    }

    /// Compares every entry with its hash, without building the document.
    pub fn verify(&self) -> Result<Digest> {
        let names: Vec<&str> = self.entries.keys().map(String::as_str).collect();
        for batch in names.chunks(VERIFIED_AT_ONCE) {
            verified(&self.archive, &self.entries, batch)?;
        }
        Ok(self.fingerprint)
    }

    fn every_image(&self) -> BTreeSet<(Owner, Key)> {
        let document = &self.outline.document;
        document
            .owners()
            .filter_map(|owner| Some((document.materials_of(&owner)?, owner)))
            .flat_map(|(held, owner)| {
                let keys = held.images.keys();
                keys.map(move |key| (owner.clone(), key.clone()))
            })
            .collect()
    }

    fn assemble(&self, contents: &mut Contents, wanted: &Wanted) -> Result<Document> {
        let mut document = self.outline.document.clone();
        for owner in document.owners().collect::<Vec<_>>() {
            if let Some(parts) = document.parts_mut(&owner) {
                parts.clear();
            }
            if let Some(materials) = document.materials_mut(&owner) {
                materials
                    .images
                    .retain(|key, _| wanted.images.contains(&(owner.clone(), key.clone())));
                for (key, image) in &mut materials.images {
                    let (bytes, _) = contents.take(&layout::image(&owner, key, image.format))?;
                    image.bytes = bytes.into();
                }
            }
        }
        for (key, file) in &self.outline.animations {
            let animation = file.clone().with_frames(|channel| {
                let times = layout::frame_times(key, &channel.key);
                let values = layout::frame_values(key, &channel.key);
                Ok::<_, Error>(Frames {
                    times: contents.array(&times, channel.frames)?,
                    values: contents.array(&values, channel.values())?,
                })
            })?;
            document.animations.insert(key.clone(), animation);
        }
        for (part, file) in &wanted.parts {
            document.insert_part(part, Arc::new(part_of(contents, part, file)?));
        }
        Ok(document)
    }
}

fn part_of(contents: &mut Contents, place: &PartRef, file: &PartFile) -> Result<Part> {
    let mut read = |mesh: MeshPlace, header: &MeshHeader| {
        header.clone().read(&mut MeshContents {
            contents: &mut *contents,
            part: place,
            mesh,
        })
    };
    Ok(Part {
        definition: file.part.clone(),
        mesh: read(MeshPlace::Shown, &file.mesh)?,
        construction: match file.construction.clone() {
            Some(construction) => {
                let cage = read(MeshPlace::Cage, &construction.cage)?;
                Some(construction.with_cage(cage))
            }
            None => None,
        },
        levels: file
            .levels
            .iter()
            .map(|(level, header)| {
                let mesh = read(MeshPlace::Level(level.clone()), header)?;
                Ok((level.clone(), mesh))
            })
            .collect::<Result<_>>()?,
    })
}

fn read_entry<S: Source>(
    archive: &Archive<S>,
    name: &str,
    entry: Option<&Entry>,
) -> Result<Vec<u8>> {
    let entry = entry.ok_or_else(|| Error::entry(name, "is missing"))?;
    if name.ends_with(layout::JSON) {
        layout::check_document_size(name, entry.len())?;
    }
    Ok(archive.read(entry)?)
}

fn check_listing<S>(archive: &Archive<S>, entries: &BTreeMap<String, Digest>) -> Result<()>
where
    S: Source,
{
    let held = archive.entries();
    if held.get(1).map(Entry::name) != Some(layout::MODEL) {
        return Err(Error::entry(layout::MODEL, "is not the second entry"));
    }
    let mut listed = entries.keys();
    for entry in &held[2..] {
        let name = entry.name();
        if listed.next().map(String::as_str) != Some(name) {
            return Err(Error::entry(name, "is not where model.json lists it"));
        }
        let expected = match layout::is_deflated(name) {
            true => Method::Deflated,
            false => Method::Stored,
        };
        if entry.method() != expected {
            return Err(Error::entry(name, "is not compressed as it should be"));
        }
    }
    match listed.next() {
        Some(name) => Err(Error::entry(name, "is missing")),
        None => Ok(()),
    }
}

fn verified<S: Source>(
    archive: &Archive<S>,
    entries: &BTreeMap<String, Digest>,
    names: &[&str],
) -> Result<Vec<(Vec<u8>, Digest)>> {
    PARALLEL
        .grain(1)
        .map(names, |name| {
            let bytes = read_entry(archive, name, archive.entry(name))?;
            let digest = Digest::from_bytes(&bytes);
            match entries.get(*name) == Some(&digest) {
                true => Ok((bytes, digest)),
                false => Err(Error::entry(name, "differs from its hash in model.json")),
            }
        })
        .into_iter()
        .collect()
}

struct Documents {
    bytes: BTreeMap<String, Vec<u8>>,
}

impl Documents {
    fn read<S: Source>(
        archive: &Archive<S>,
        entries: &BTreeMap<String, Digest>,
    ) -> Result<Documents> {
        let names: Vec<&str> = entries
            .keys()
            .map(String::as_str)
            .filter(|name| name.ends_with(layout::JSON))
            .collect();
        let bytes = verified(archive, entries, &names)?;
        Ok(Documents {
            bytes: names
                .into_iter()
                .map(str::to_owned)
                .zip(bytes.into_iter().map(|(bytes, _)| bytes))
                .collect(),
        })
    }

    fn outline(&mut self, info: ModelInfo) -> Result<Outline> {
        let mut document = shared::take_all(info, self)?;
        let mut parts = BTreeMap::new();
        let mut animations = BTreeMap::new();
        for path in self.paths() {
            match layout::place(&path) {
                Some(Place::Part(part)) => {
                    if let Some(file) = self.take::<PartFile>(&path)? {
                        parts.insert(part, file);
                    }
                }
                Some(Place::Animation(key)) => {
                    if let Some(file) = self.take::<AnimationFile>(&path)? {
                        document
                            .animations
                            .insert(key.clone(), file.clone().outline());
                        animations.insert(key, file);
                    }
                }
                Some(Place::Outfit(_)) | None => {}
            }
        }
        if let Some(part) = parts
            .keys()
            .find(|part: &&PartRef| document.parts_of(&part.owner).is_none())
        {
            return Err(Error::entry(&layout::part(part), "belongs to no outfit"));
        }
        for (place, file) in &parts {
            document.insert_part(place, Arc::new(file.clone().outline()));
        }
        for owner in document.owners().collect::<Vec<_>>() {
            if let Some(file) = self.take::<MaterialsFile>(&layout::materials(&owner))?
                && let Some(held) = document.materials_mut(&owner)
            {
                *held = file.outline();
            }
        }
        Ok(Outline {
            document,
            parts,
            animations,
        })
    }

    fn finish(self) -> Result<()> {
        match self.bytes.keys().next() {
            Some(name) => Err(Error::entry(name, "is not a document of the model")),
            None => Ok(()),
        }
    }
}

impl Supply for Documents {
    type Error = Error;

    fn paths(&self) -> Vec<String> {
        self.bytes.keys().cloned().collect()
    }

    fn take<T: DeserializeOwned + Serialize>(&mut self, path: &str) -> Result<Option<T>> {
        let Some(bytes) = self.bytes.remove(path) else {
            return Ok(None);
        };
        json::decode(&bytes)
            .map(Some)
            .map_err(|source| Error::Json {
                entry: path.to_owned(),
                source,
            })
    }

    fn needed<T: DeserializeOwned + Serialize + Default>(&mut self, path: &str) -> Result<T> {
        self.take(path)?
            .ok_or_else(|| Error::entry(path, "is missing"))
    }
}

struct Contents {
    entries: FxHashMap<String, (Vec<u8>, Digest)>,
    used: FxHashSet<String>,
}

impl Contents {
    fn read<S: Source>(reader: &Reader<S>, wanted: &Wanted) -> Result<Contents> {
        let outline = &reader.outline;
        let folders: Vec<String> = wanted
            .parts
            .iter()
            .flat_map(|(part, file)| {
                let places = file.mesh_places();
                places.map(move |place| layout::mesh_folder(part, &place))
            })
            .collect();
        let mut names: Vec<String> = folders
            .iter()
            .flat_map(|folder| {
                reader
                    .entries
                    .range(folder.to_owned()..)
                    .take_while(move |(name, _)| name.starts_with(folder))
                    .map(|(name, _)| name.clone())
            })
            .filter(|name| !name.ends_with(layout::JSON))
            .collect();
        for (key, file) in &outline.animations {
            for channel in file.channels.iter().filter(|channel| channel.frames > 0) {
                names.push(layout::frame_times(key, &channel.key));
                names.push(layout::frame_values(key, &channel.key));
            }
        }
        for (owner, key) in &wanted.images {
            let held = outline.document.materials_of(owner);
            if let Some(image) = held.and_then(|held| held.images.get(key)) {
                names.push(layout::image(owner, key, image.format));
            }
        }
        let borrowed: Vec<&str> = names.iter().map(String::as_str).collect();
        let bytes = verified(&reader.archive, &reader.entries, &borrowed)?;
        Ok(Contents {
            entries: names.into_iter().zip(bytes).collect(),
            used: FxHashSet::default(),
        })
    }

    fn take(&mut self, name: &str) -> Result<(Vec<u8>, Digest)> {
        let taken = self
            .entries
            .remove(name)
            .ok_or_else(|| Error::entry(name, "is missing"))?;
        self.used.insert(name.to_owned());
        Ok(taken)
    }

    fn array<T: Element>(&mut self, name: &str, count: u32) -> Result<Array<T>> {
        if count == 0 {
            return Ok(Array::new());
        }
        let (bytes, digest) = self.take(name)?;
        let expected = u64::from(count) * size_of::<T>() as u64;
        if bytes.len() as u64 != expected {
            let reason = format!("holds {} bytes, expected {expected}", bytes.len());
            return Err(Error::entry(name, reason));
        }
        Array::from_bytes(&bytes, digest).ok_or_else(|| Error::entry(name, "holds a broken value"))
    }
}

struct MeshContents<'a> {
    contents: &'a mut Contents,
    part: &'a PartRef,
    mesh: MeshPlace,
}

impl ArrayReader for MeshContents<'_> {
    type Error = Error;

    fn read<T: Element>(&mut self, name: &str, count: u32) -> Result<Array<T>> {
        let name = layout::array(self.part, &self.mesh, name);
        self.contents.array(&name, count)
    }

    fn mismatch(&self) -> Error {
        Error::entry(
            &layout::part(self.part),
            "names an array that has no values",
        )
    }
}
