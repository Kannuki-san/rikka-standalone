use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::FxHashMap;

use super::table::Renaming;
use super::{Change, Changes, MeshChange, Row, RowKey, Step, compare, tree};
use crate::document::{Document, MeshPlace};
use crate::error::Result;
use crate::mesh::{IdShift, Mesh};
use crate::reference::{Owner, PartRef};

/// Two versions made from the same one.
#[derive(Clone, Debug, PartialEq)]
pub struct Branches {
    pub ours: Changes,
    /// What the other version changed, with its new points and faces renumbered so that they
    /// can be added to ours. Changes both made alike are left out.
    pub theirs: Changes,
    pub conflicts: Vec<Conflict>,
}

/// A place both versions changed to different values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub place: String,
}

/// Compares two versions with the one both were made from. Without conflicts, applying
/// `theirs` to our version joins them.
pub fn compare_branches(base: &Document, ours: &Document, theirs: &Document) -> Result<Branches> {
    let theirs = renumbered(base, ours, theirs);
    let mut branches = Branches {
        ours: compare(base, ours)?,
        theirs: compare(base, &theirs)?,
        conflicts: Vec::new(),
    };
    branches.settle_documents();
    branches.settle_meshes();
    branches.settle_images();
    branches.settle_frames();
    Ok(branches)
}

fn renumbered(base: &Document, ours: &Document, theirs: &Document) -> Document {
    let mut result = theirs.clone();
    let places: Vec<PartRef> = theirs.parts().map(|(place, _)| place).collect();
    for place in places {
        let (Some(base), Some(ours)) = (base.part(&place), ours.part(&place)) else {
            continue;
        };
        let shift = |base: &Mesh, ours: &Mesh, theirs: &Mesh| -> Option<IdShift> {
            let is_shared = base.lineage == ours.lineage && base.lineage == theirs.lineage;
            let shift = IdShift {
                points_from: base.next_point_id,
                points_by: ours.next_point_id.checked_sub(base.next_point_id)?,
                faces_from: base.next_face_id,
                faces_by: ours.next_face_id.checked_sub(base.next_face_id)?,
            };
            (is_shared && (shift.points_by > 0 || shift.faces_by > 0)).then_some(shift)
        };
        let Some(part) = result.part_mut(&place) else {
            continue;
        };
        for (at, mesh) in part.meshes_mut() {
            if let (Some(base), Some(ours)) = (base.mesh_at(&at), ours.mesh_at(&at))
                && let Some(shift) = shift(base, ours, mesh)
            {
                mesh.shift_ids(&shift);
            }
        }
    }
    result
}

fn overlaps(one: &[Step], other: &[Step]) -> bool {
    one.starts_with(other) || other.starts_with(one)
}

impl Branches {
    fn settle_documents(&mut self) {
        let ours: BTreeMap<&str, &Vec<Change>> = self
            .ours
            .documents
            .iter()
            .map(|document| (document.document.as_str(), &document.changes))
            .collect();
        for document in &mut self.theirs.documents {
            let Some(held) = ours.get(document.document.as_str()) else {
                continue;
            };
            document.changes.retain(|change| {
                let mut touching = held
                    .iter()
                    .filter(|held| overlaps(&held.path, &change.path));
                match touching.next() {
                    None => true,
                    Some(held) if held.path == change.path && held.after == change.after => false,
                    Some(_) => {
                        self.conflicts.push(Conflict {
                            place: tree::describe(&document.document, &change.path),
                        });
                        true
                    }
                }
            });
        }
        self.theirs
            .documents
            .retain(|document| !document.changes.is_empty());
    }

    fn settle_meshes(&mut self) {
        for theirs in &mut self.theirs.meshes {
            let place = |change: &MeshChange| (change.part.clone(), change.mesh.clone());
            let Some(ours) = self
                .ours
                .meshes
                .iter()
                .find(|ours| place(ours) == place(theirs))
            else {
                continue;
            };
            let name = match &theirs.mesh {
                MeshPlace::Shown => theirs.part.to_string(),
                MeshPlace::Cage => format!("{} cage", theirs.part),
                MeshPlace::Level(level) => format!("{} {level}", theirs.part),
            };
            if ours.rebuilt || theirs.rebuilt {
                self.conflicts.push(Conflict { place: name });
                continue;
            }
            let [our_names, their_names] = Renaming::to_common([ours, theirs]);
            for column in &mut theirs.columns {
                let Some(held) = ours
                    .columns
                    .iter()
                    .find(|held| held.column == column.column)
                else {
                    continue;
                };
                let held = our_names.rows(held);
                let held: FxHashMap<RowKey, &Option<Row>> =
                    held.iter().map(|row| (row.key, &row.after)).collect();
                let is_same: Vec<Option<bool>> = their_names
                    .rows(column)
                    .iter()
                    .map(|row| held.get(&row.key).map(|after| **after == row.after))
                    .collect();
                let differing = is_same.iter().filter(|same| **same == Some(false)).count();
                let mut is_same = is_same.into_iter();
                column
                    .rows
                    .retain(|_| is_same.next().flatten() != Some(true));
                if differing > 0 {
                    self.conflicts.push(Conflict {
                        place: format!("{name} {}: {differing} elements", column.column),
                    });
                }
            }
            theirs.columns.retain(|column| !column.rows.is_empty());
        }
    }

    fn settle_frames(&mut self) {
        let ours: BTreeMap<_, _> = self
            .ours
            .frames
            .iter()
            .map(|frames| ((&frames.animation, &frames.channel), &frames.after))
            .collect();
        self.theirs.frames.retain(
            |frames| match ours.get(&(&frames.animation, &frames.channel)) {
                None => true,
                Some(after) if **after == frames.after => false,
                Some(_) => {
                    self.conflicts.push(Conflict {
                        place: format!("animation {}#{}", frames.animation, frames.channel),
                    });
                    true
                }
            },
        );
    }

    fn settle_images(&mut self) {
        let ours: BTreeMap<(&str, &str), &Option<Arc<[u8]>>> = self
            .ours
            .images
            .iter()
            .map(|image| ((image.owner.as_str(), image.image.as_str()), &image.after))
            .collect();
        self.theirs.images.retain(|image| {
            match ours.get(&(image.owner.as_str(), image.image.as_str())) {
                None => true,
                Some(after) if **after == image.after => false,
                Some(_) => {
                    let owner: &Owner = &image.owner;
                    self.conflicts.push(Conflict {
                        place: format!("image {}#{}", owner.as_str(), image.image),
                    });
                    true
                }
            }
        });
    }
}
