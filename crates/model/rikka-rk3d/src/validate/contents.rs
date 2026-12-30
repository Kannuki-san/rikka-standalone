use super::report::{Problem, Report};
use crate::PARALLEL;
use crate::document::{Animation, Document, ImageFormat, Materials, Part};
use crate::mesh;
use crate::reference::PartRef;
use crate::store::layout;

type Broken = Vec<(String, String)>;

pub(super) fn check(document: &Document, report: &mut Report) {
    for (key, held) in &document.animations {
        animation(&layout::animation(key), held, report);
    }
    for owner in document.owners() {
        if let Some(materials) = document.materials_of(&owner) {
            images(&layout::materials(&owner), materials, report);
        }
    }
    let parts: Vec<(PartRef, &Part)> = document.parts().collect();
    let found = PARALLEL.grain(1).map(&parts, |(_, part)| broken(part));
    for ((place, _), broken) in parts.iter().zip(found) {
        for (element, reason) in broken {
            report.add(Problem::BrokenMesh, &layout::part(place), element, reason);
        }
    }
}

fn animation(document: &str, animation: &Animation, report: &mut Report) {
    for channel in &animation.channels {
        let frames = &channel.frames;
        let mut fail = |reason: String| {
            report.add(Problem::InvalidValue, document, &channel.key, reason);
        };
        if frames.times.is_empty() || !frames.times.is_sorted_by(|one, other| one < other) {
            fail("times do not rise".to_owned());
        }
        let numbers = channel.interpolation.numbers_per_frame(&channel.target);
        let (actual, expected) = (frames.values.len(), frames.times.len() * numbers);
        if actual != expected {
            fail(format!("has {actual} values, expected {expected}"));
        }
        let mut numbers = frames.times.iter().chain(frames.values.iter());
        if !numbers.all(|number| number.is_finite()) {
            fail("a number is not finite".to_owned());
        }
    }
}

fn images(document: &str, materials: &Materials, report: &mut Report) {
    for (key, image) in &materials.images {
        let detected = ImageFormat::detect(&image.bytes);
        if detected == Some(image.format) {
            continue;
        }
        let reason = match detected {
            Some(format) => format!("is said to be {:?} but is {format:?}", image.format),
            None => format!("does not look like {:?}", image.format),
        };
        report.add(Problem::BrokenImage, document, key, reason);
    }
}

fn broken(part: &Part) -> Broken {
    let slots = part.definition.materials.len();
    let mut found = Vec::new();
    for (place, mesh) in part.meshes() {
        let prefix = place.prefix();
        mesh::check(mesh, &mut |array, reason| {
            found.push((format!("{prefix}{array}"), reason));
        });
        let mut fail = |reason: String| found.push((format!("{prefix}face-materials"), reason));
        if slots == 0 && mesh.face_count() > 0 {
            fail("the part has no material slot for its faces".to_owned());
        }
        let missing = mesh
            .face_materials
            .iter()
            .find(|&&slot| usize::from(slot) >= slots.max(1));
        if let Some(slot) = missing {
            fail(format!("material slot {slot} of {slots} does not exist"));
        }
        if !mesh.face_materials.is_empty() && mesh.face_materials.iter().all(|&slot| slot == 0) {
            fail("is all 0 and must be left out".to_owned());
        }
    }
    found
}
