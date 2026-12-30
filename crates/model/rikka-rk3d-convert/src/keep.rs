use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use rikka_model_core::{
    Garment as ShownGarment, Garments, Hold as ShownHold, Model, ModelFile, Registry,
};
use rikka_physics_tailor::{CLOSE_BY_HAND, ClothSettings, FIXED_BY_HAND, altered, fastener_place};
use rikka_rk3d::{
    Closure, Document, EXTENSION, ElementRef, Garment, Hold, HoldTo, Key, Loaded, Mesh, Overwrite,
    PartRef, Region,
};
use rikka_spatial::PointTree;

use crate::container::outfit_of;
use crate::error::Result;
use crate::import::FromFile;
use crate::show::show;

/// Keeps what a person set on the clothes of a model file: in the file itself if it is a `.rk3d`,
/// or else in a new `.rk3d` beside it that holds the whole model. Tells which file has them.
pub fn save_cloth_settings(
    file: &ModelFile,
    registry: Arc<Registry>,
    cloth_settings: &ClothSettings,
) -> Result<PathBuf> {
    let path = file.path();
    let is_document = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(EXTENSION));
    if is_document {
        let Loaded {
            mut document,
            fingerprint,
        } = Document::load(path)?;
        let outfit = match file.member() {
            Some(member) => outfit_of(member),
            None => document.info.default_outfit.clone(),
        };
        keep_cloth_settings(&mut document, outfit.as_ref(), cloth_settings)?;
        document.save(path, Overwrite::Unchanged(fingerprint))?;
        return Ok(path.to_owned());
    }
    let made = FromFile::new(file, registry)
        .cloth_settings(cloth_settings.clone())
        .convert()?;
    let stem = file.stem();
    let first = path.with_file_name(format!("{stem}.{EXTENSION}"));
    let others = (2u32..).map(|number| path.with_file_name(format!("{stem} {number}.{EXTENSION}")));
    let names = std::iter::once(first.clone()).chain(others);
    Ok(made.document.save_unused(&first, names)?)
}

/// Works what a person set on the clothes of a shown outfit into the document: what they are made
/// of, where they are held and how their fasteners sit. The settings have to be made on what
/// [`show`] makes of the same document and outfit. Tells which parts changed.
pub fn keep_cloth_settings(
    document: &mut Document,
    outfit: Option<&Key>,
    cloth_settings: &ClothSettings,
) -> Result<Vec<PartRef>> {
    let shown = show(document, outfit)?;
    let Some(changed) = altered(&shown.model, cloth_settings) else {
        return Ok(Vec::new());
    };
    let before = shown
        .model
        .extensions
        .get::<Garments>()
        .cloned()
        .unwrap_or_default();
    let mut kept = Vec::new();
    for (garment, before) in changed.garments.iter().zip(&before.garments) {
        let Some((place, points)) = shown
            .points
            .iter()
            .find(|(place, _)| place.to_string() == garment.name)
        else {
            continue;
        };
        let Some(part) = document.part_mut(place) else {
            continue;
        };
        let Some(definition) = part.definition.garment.as_mut() else {
            continue;
        };
        let known = definition.clone();
        if let Some(fabric) = cloth_settings.fabric(&garment.name) {
            definition.fabric = fabric;
        }
        keep_fasteners(definition, &shown.model, place, garment, cloth_settings);
        if garment.holds != before.holds {
            let cage = part.construction.as_mut().map(|held| &mut held.cage);
            let meshes = Meshes {
                shown: &mut part.mesh,
                cage,
            };
            let changed = Repainted {
                now: &garment.holds,
                before: &before.holds,
                points,
            };
            definition.holds = keep_holds(&changed, meshes, &known, place);
        }
        if *definition != known || garment.holds != before.holds {
            kept.push(place.clone());
        }
    }
    Ok(kept)
}

fn keep_fasteners(
    definition: &mut Garment,
    model: &Model,
    place: &PartRef,
    garment: &ShownGarment,
    cloth_settings: &ClothSettings,
) {
    for fastener in &mut definition.fasteners {
        let name = place.element(fastener.key.clone()).to_string();
        let settings = cloth_settings.fastener(&name);
        if let Some(strength) = settings.strength {
            fastener.strength = strength.newtons();
        }
        let at = garment.fasteners.iter().position(|held| held.name == name);
        let seat = at.and_then(|at| fastener_place(model, garment, at));
        if let (Some(_), Some(seat)) = (settings.place, seat) {
            match &mut fastener.closure {
                Closure::Button {
                    on: one,
                    hole: other,
                }
                | Closure::Hook {
                    on: one,
                    eye: other,
                } => {
                    one.at = seat;
                    other.at = seat;
                }
                Closure::Snap {
                    sides: [one, other],
                } => {
                    one.at = seat;
                    other.at = seat;
                }
                Closure::Zipper { .. }
                | Closure::Tape { .. }
                | Closure::Buckle { .. }
                | Closure::Lacing { .. }
                | Closure::Tie { .. } => {}
            }
        }
    }
}

struct Repainted<'s> {
    now: &'s [ShownHold],
    before: &'s [ShownHold],
    points: &'s [u32],
}

fn keep_holds(
    changed: &Repainted<'_>,
    meshes: Meshes<'_>,
    garment: &Garment,
    place: &PartRef,
) -> Vec<Hold> {
    let known: BTreeMap<&str, &Hold> = garment
        .holds
        .iter()
        .map(|hold| (hold.key.as_str(), hold))
        .collect();
    let Meshes { shown, mut cage } = meshes;
    let beneath: Option<Vec<usize>> = cage.as_deref().map(|cage| nearest(cage, shown));
    let mut kept = Vec::new();
    for hold in changed.now {
        let old = known.get(hold.name.as_str()).copied();
        let is_same = changed.before.contains(hold);
        if let (Some(old), true) = (old, is_same) {
            kept.push(old.clone());
            continue;
        }
        let mut within = vec![false; shown.point_count()];
        for &vertex in &hold.vertices {
            within[changed.points[vertex as usize] as usize] = true;
        }
        let is_by_hand = [FIXED_BY_HAND, CLOSE_BY_HAND].contains(&hold.name.as_str());
        let shrinks = old.filter(|_| !is_by_hand);
        let Ok(key) = Key::new(hold.name.as_str()) else {
            continue;
        };
        let region = garment.region_of_hold(&key, place, shown.regions.keys());
        if !mark(shown, &region, &within, shrinks) {
            continue;
        }
        if let (Some(cage), Some(beneath)) = (cage.as_deref_mut(), &beneath) {
            let within: Vec<bool> = beneath.iter().map(|&point| within[point]).collect();
            mark(cage, &region, &within, shrinks);
        }
        kept.push(Hold {
            region: ElementRef::local(region),
            to: old.map_or(HoldTo::Body, |old| old.to.clone()),
            how: hold.how,
            key,
        });
    }
    kept
}

struct Meshes<'p> {
    shown: &'p mut Mesh,
    cage: Option<&'p mut Mesh>,
}

fn nearest(cage: &Mesh, shown: &Mesh) -> Vec<usize> {
    let points = PointTree::new(shown.positions.iter().copied());
    let places = cage.positions.iter();
    places
        .map(|place| {
            points
                .nearest(*place)
                .map_or(0, |point| point.index as usize)
        })
        .collect()
}

fn mark(mesh: &mut Mesh, key: &Key, within: &[bool], shrinks: Option<&Hold>) -> bool {
    let faces = faces(mesh, within, shrinks);
    if faces.is_empty() {
        return false;
    }
    let name = match mesh.regions.get(key) {
        Some(region) => region.name.clone(),
        None => title(key.as_str()),
    };
    let region = Region {
        name,
        faces: faces.into(),
    };
    mesh.regions.insert(key.clone(), region);
    true
}

fn faces(mesh: &Mesh, within: &[bool], shrinks: Option<&Hold>) -> Vec<u32> {
    let held = shrinks.and_then(|hold| mesh.regions.get(&hold.region.key));
    let is_within = |face: usize| {
        let corners = &mesh.corners[mesh.face_corners(face)];
        corners.iter().all(|&point| within[point as usize])
    };
    let whole: Vec<u32> = (0..mesh.face_count())
        .filter(|&face| is_within(face))
        .map(|face| mesh.faces[face])
        .collect();
    match held {
        Some(region) => whole
            .into_iter()
            .filter(|id| region.faces.binary_search(id).is_ok())
            .collect(),
        None => whole,
    }
}

fn title(name: &str) -> String {
    let mut words = name.replace('-', " ");
    if let Some(first) = words.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    words
}
