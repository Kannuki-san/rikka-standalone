mod apply;
mod branch;
mod surface;
mod table;
mod tree;

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;
use smallvec::SmallVec;

pub use apply::PatchError;
pub use branch::{Branches, Conflict, compare_branches};
pub use surface::{Adopted, SurfaceDifference, compare_surfaces};

use crate::document::{Document, Frames, Materials, MeshPlace};
use crate::error::Result;
use crate::key::Key;
use crate::mesh::{ElementKind, Mesh};
use crate::reference::{ElementRef, Owner, PartRef};
use crate::store::layout::{self, Place};
use table::Surface;

/// The ids that name an element: a point or face, two points of an edge, or a
/// [`CornerId`](crate::CornerId). Unused places are 0.
pub type RowKey = [u32; 3];

/// The numbers one element has in one array, floats as their bits.
pub type Row = SmallVec<[u32; 4]>;

/// Every difference between two versions of a document, with the values of both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    pub renames: Vec<Rename>,
    pub documents: Vec<DocumentChange>,
    pub meshes: Vec<MeshChange>,
    pub images: Vec<ImageChange>,
    pub frames: Vec<FramesChange>,
}

/// A key that changed together with everything that names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rename {
    Outfit {
        from: Key,
        to: Key,
    },
    Part {
        from: PartRef,
        to: PartRef,
    },
    Element {
        names: crate::edit::ElementNames,
        from: ElementRef,
        to: ElementRef,
    },
}

/// The changes inside one JSON document, by the path of its entry.
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentChange {
    pub document: String,
    pub changes: Vec<Change>,
}

impl DocumentChange {
    /// The part whose definition changed, if it is one.
    #[must_use]
    pub fn part(&self) -> Option<PartRef> {
        match layout::place(&self.document)? {
            Place::Part(part) => Some(part),
            Place::Animation(_) | Place::Outfit(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: Vec<Step>,
    pub before: Option<Value>,
    pub after: Option<Value>,
    /// Where the item stands in its list, when the change adds or removes one.
    pub position: Option<Position>,
}

/// A place in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Position {
    First,
    /// Right after the item with this key.
    After(String),
}

/// One step from a document to the value that changed.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Step {
    Field(String),
    /// The item of a list that has this key.
    Item(String),
    /// The order of a list; the values are its keys.
    Order,
}

impl std::fmt::Display for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Field(name) => write!(f, ".{name}"),
            Self::Item(key) => write!(f, "[{key}]"),
            Self::Order => f.write_str(" order"),
        }
    }
}

/// The changes to the arrays of one mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshChange {
    pub part: PartRef,
    /// Which mesh of the part.
    pub mesh: MeshPlace,
    /// The ids do not mean the same before and after; compare the surfaces instead.
    pub rebuilt: bool,
    pub next_point_id: [u32; 2],
    pub next_face_id: [u32; 2],
    /// The bones rows of `weights` count through.
    pub joints: Vec<ElementRef>,
    /// The material slots rows of `face-materials` count through.
    pub slots: Vec<Key>,
    pub columns: Vec<ColumnChange>,
}

/// The changed elements of one array.
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnChange {
    /// The name of the array, such as `positions` or `morphs/smile/positions`.
    pub column: String,
    pub on: ElementKind,
    pub rows: Vec<RowChange>,
}

/// The numbers of one element. Absent ones mean the element is not in the array.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowChange {
    pub key: RowKey,
    pub before: Option<Row>,
    pub after: Option<Row>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageChange {
    pub owner: Owner,
    pub image: Key,
    pub before: Option<Arc<[u8]>>,
    pub after: Option<Arc<[u8]>>,
}

/// The frames of one channel of an animation, which change as a whole.
#[derive(Clone, Debug, PartialEq)]
pub struct FramesChange {
    pub animation: Key,
    pub channel: Key,
    pub before: Option<Frames>,
    pub after: Option<Frames>,
}

impl Changes {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.renames.is_empty()
            && self.documents.is_empty()
            && self.meshes.is_empty()
            && self.images.is_empty()
            && self.frames.is_empty()
    }

    /// The changes that lead back.
    #[must_use]
    pub fn inverted(&self) -> Changes {
        Changes {
            renames: self
                .renames
                .iter()
                .rev()
                .map(|rename| match rename.clone() {
                    Rename::Outfit { from, to } => Rename::Outfit { from: to, to: from },
                    Rename::Part { from, to } => Rename::Part { from: to, to: from },
                    Rename::Element { names, from, to } => Rename::Element {
                        names,
                        from: to,
                        to: from,
                    },
                })
                .collect(),
            documents: self
                .documents
                .iter()
                .map(|document| DocumentChange {
                    document: document.document.clone(),
                    changes: document
                        .changes
                        .iter()
                        .map(|change| Change {
                            path: change.path.clone(),
                            before: change.after.clone(),
                            after: change.before.clone(),
                            position: change.position.clone(),
                        })
                        .collect(),
                })
                .collect(),
            meshes: self
                .meshes
                .iter()
                .map(|mesh| MeshChange {
                    next_point_id: [mesh.next_point_id[1], mesh.next_point_id[0]],
                    next_face_id: [mesh.next_face_id[1], mesh.next_face_id[0]],
                    columns: mesh
                        .columns
                        .iter()
                        .map(|column| ColumnChange {
                            rows: column
                                .rows
                                .iter()
                                .map(|row| RowChange {
                                    key: row.key,
                                    before: row.after.clone(),
                                    after: row.before.clone(),
                                })
                                .collect(),
                            ..column.clone()
                        })
                        .collect(),
                    ..mesh.clone()
                })
                .collect(),
            images: self
                .images
                .iter()
                .map(|image| ImageChange {
                    before: image.after.clone(),
                    after: image.before.clone(),
                    ..image.clone()
                })
                .collect(),
            frames: self
                .frames
                .iter()
                .map(|frames| FramesChange {
                    before: frames.after.clone(),
                    after: frames.before.clone(),
                    ..frames.clone()
                })
                .collect(),
        }
    }
}

impl MeshChange {
    /// The points that moved and how far, by id.
    #[must_use]
    pub fn moved_points(&self) -> Vec<(u32, f32)> {
        let vector = |row: &Row| -> Option<glam::Vec3> {
            Some(glam::Vec3::new(
                f32::from_bits(*row.first()?),
                f32::from_bits(*row.get(1)?),
                f32::from_bits(*row.get(2)?),
            ))
        };
        self.columns
            .iter()
            .filter(|column| column.column == "positions")
            .flat_map(|column| &column.rows)
            .filter_map(|row| {
                let (before, after) = (row.before.as_ref()?, row.after.as_ref()?);
                Some((row.key[0], vector(before)?.distance(vector(after)?)))
            })
            .collect()
    }
}

/// Finds what changed when one version was made from the other. Entries with equal hashes are
/// not looked into.
pub fn compare(before: &Document, after: &Document) -> Result<Changes> {
    let mut changes = Changes {
        documents: tree::compare(&tree::documents(before)?, &tree::documents(after)?),
        ..Changes::default()
    };
    let empty = |mesh: &Mesh| Mesh {
        next_point_id: 0,
        next_face_id: 0,
        ..Mesh::new(mesh.lineage)
    };
    let (old, new) = (surfaces(before), surfaces(after));
    let mut places: Vec<&(PartRef, MeshPlace)> = old.keys().chain(new.keys()).collect();
    places.sort_unstable();
    places.dedup();
    for place in places {
        let (one, other) = (old.get(place).copied(), new.get(place).copied());
        if let (Some(one), Some(other)) = (one, other)
            && one.mesh == other.mesh
            && one.has_slots_of(other.slots)
        {
            continue;
        }
        let blank = match one.or(other) {
            Some(surface) => empty(surface.mesh),
            None => continue,
        };
        let blank = Surface {
            mesh: &blank,
            slots: &[],
        };
        changes.meshes.extend(table::compare(
            place,
            one.unwrap_or(blank),
            other.unwrap_or(blank),
        ));
    }
    changes.images = images(before, after);
    changes.frames = frames(before, after);
    Ok(changes)
}

fn frames(before: &Document, after: &Document) -> Vec<FramesChange> {
    let (old, new) = (frames_of(before), frames_of(after));
    let mut places: Vec<_> = old.keys().chain(new.keys()).copied().collect();
    places.sort_unstable();
    places.dedup();
    places
        .into_iter()
        .filter_map(|place| {
            let (before, after) = (old.get(&place).copied(), new.get(&place).copied());
            (before != after).then(|| FramesChange {
                animation: place.0.clone(),
                channel: place.1.clone(),
                before: before.cloned(),
                after: after.cloned(),
            })
        })
        .collect()
}

fn frames_of(document: &Document) -> BTreeMap<(&Key, &Key), &Frames> {
    document
        .animations
        .iter()
        .flat_map(|(key, animation)| {
            let channels = animation.channels.iter();
            channels.map(move |channel| ((key, &channel.key), &channel.frames))
        })
        .collect()
}

fn surfaces(document: &Document) -> BTreeMap<(PartRef, MeshPlace), Surface<'_>> {
    document
        .parts()
        .flat_map(|(place, part)| {
            let slots = &part.definition.materials;
            part.meshes()
                .map(move |(at, mesh)| ((place.clone(), at), Surface { mesh, slots }))
        })
        .collect()
}

type HeldImages = BTreeMap<(String, Key), (Owner, Arc<[u8]>)>;

fn images(before: &Document, after: &Document) -> Vec<ImageChange> {
    let held = |document: &Document| -> HeldImages {
        document
            .owners()
            .filter_map(|owner| Some((owner.clone(), document.materials_of(&owner)?)))
            .flat_map(|(owner, materials): (Owner, &Materials)| {
                materials
                    .images
                    .iter()
                    .map(|(key, image)| {
                        (
                            (owner.as_str().to_owned(), key.clone()),
                            (owner.clone(), Arc::clone(&image.bytes)),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let (old, new) = (held(before), held(after));
    let mut places: Vec<&(String, Key)> = old.keys().chain(new.keys()).collect();
    places.sort_unstable();
    places.dedup();
    places
        .into_iter()
        .filter_map(|place| {
            let (one, other) = (old.get(place), new.get(place));
            let bytes =
                |held: Option<&(Owner, Arc<[u8]>)>| held.map(|(_, bytes)| Arc::clone(bytes));
            let (before, after) = (bytes(one), bytes(other));
            let (owner, _) = one.or(other)?;
            (before != after).then(|| ImageChange {
                owner: owner.clone(),
                image: place.1.clone(),
                before,
                after,
            })
        })
        .collect()
}
