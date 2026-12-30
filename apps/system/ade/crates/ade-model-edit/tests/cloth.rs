use glam::Vec3;
use rikka_rk3d::{Closure, Document, Fabric, Holding, Key, Mesh, NaturalShape};
use serde_json::json;

use crate::support::{done, figure, part, tried};

const SKIRT: &str = "uniform/skirt";

fn key(name: &str) -> Key {
    Key::new(name).unwrap()
}

fn skirt() -> Document {
    done(
        &figure(),
        json!([
            { "op": "shape.loft", "part": SKIRT, "slot": "bottom", "rows": 10, "sections": [
                { "at": [0.0, 1.05, 0.0], "width": 0.3, "depth": 0.2 },
                { "at": [0.0, 0.6, 0.0], "width": 0.6, "depth": 0.5 },
            ] },
            { "op": "cloth.set", "part": SKIRT, "fabric": "denim",
              "fabrics": {} },
        ]),
    )
    .document
}

fn line(mesh: &Mesh, name: &str) -> Vec<Vec3> {
    let path = &mesh.paths[&key(name)];
    path.points
        .iter()
        .map(|&id| mesh.positions[mesh.point_index(id).unwrap()])
        .collect()
}

#[test]
fn a_cut_from_the_rim_opens_a_skirt_until_its_end() {
    let before = skirt();
    let made = done(
        &before,
        json!([
            { "op": "cloth.opening", "part": SKIRT, "opening": "front", "gap": 0.002,
              "cut": [[0.0, 1.05, 0.1], [0.0, 0.8, 0.19]] },
            { "op": "cloth.fastener", "part": SKIRT, "fastener": "zip", "kind": "zipper",
              "opening": "front" },
            { "op": "cloth.fastener", "part": SKIRT, "fastener": "button", "kind": "button",
              "opening": "front", "at": [0.0, 1.05, 0.1], "strength": 40 },
        ]),
    );
    let skirt = part(&made.document, SKIRT);
    let sides = ["front-over", "front-under"].map(|side| line(&skirt.mesh, side));
    let count = sides[0].len();
    assert_eq!(count, sides[1].len());
    assert_eq!(
        skirt.mesh.point_count(),
        part(&before, SKIRT).mesh.point_count() + count - 1
    );
    let apart: Vec<f32> = sides[0]
        .iter()
        .zip(&sides[1])
        .map(|(one, other)| one.distance(*other))
        .collect();
    let (end, open) = apart.split_last().unwrap();
    assert_eq!(*end, 0.0, "a cut that ends in the cloth ends in one point");
    assert!(
        open.iter().all(|gap| (0.0015..0.0025).contains(gap)),
        "{apart:?}"
    );
    assert!(
        sides[0][0].x > sides[1][0].x,
        "the first side is on the left"
    );
    let garment = skirt.definition.garment.as_ref().unwrap();
    assert_eq!(garment.fabric, Fabric::DENIM);
    let button = garment.fastener(&key("button")).unwrap();
    assert_eq!(button.strength, Some(40.0));
    let Closure::Button { on, hole } = &button.closure else {
        panic!("a button");
    };
    assert!(on.at < 0.05 && hole.at < 0.05);
}

#[test]
fn a_cut_across_a_thick_belt_opens_its_back_too() {
    const BELT: &str = "uniform/belt";
    let belt = done(
        &figure(),
        json!([
            { "op": "shape.loft", "part": BELT, "slot": "accessories", "rows": 2, "sections": [
                { "at": [0.0, 1.04, 0.0], "width": 0.3, "depth": 0.2 },
                { "at": [0.0, 1.0, 0.0], "width": 0.3, "depth": 0.2 },
            ] },
            { "op": "mesh.thicken", "part": BELT, "thickness": 0.004 },
            { "op": "cloth.set", "part": BELT, "fabric": "leather" },
        ]),
    )
    .document;
    let front = part(&belt, BELT)
        .mesh
        .positions
        .iter()
        .map(|point| point.z)
        .fold(f32::MIN, f32::max);
    let made = done(
        &belt,
        json!([
            { "op": "cloth.opening", "part": BELT, "opening": "side",
              "cut": [[0.0, 1.04, front], [0.0, 1.0, front]] },
        ]),
    );
    let rims = |document: &Document| {
        let mesh = part(document, BELT).mesh.to_polymesh();
        let rims = rikka_mesh_build::rims(&mesh).into_iter();
        let depths = rims.map(|rim| {
            let points = rim.points.iter();
            let depths = points.map(|&point| mesh.positions[point as usize].z);
            let (least, most) = depths.fold((f32::MAX, f32::MIN), |(least, most), depth| {
                (least.min(depth), most.max(depth))
            });
            most - least
        });
        depths.collect::<Vec<f32>>()
    };
    assert!(rims(&belt).is_empty(), "a closed ring");
    let ends = rims(&made.document);
    assert_eq!(ends.len(), 2, "a strap with two ends");
    assert!(ends.iter().all(|depth| *depth > 0.003), "{ends:?}");
}

#[test]
fn a_cut_goes_on_over_a_hem_that_is_turned_in() {
    const BELT: &str = "uniform/belt";
    let ring = |height: f32, width: f32| json!({ "at": [0.0, height, 0.0], "width": width, "depth": width });
    let made = done(
        &figure(),
        json!([
            { "op": "shape.loft", "part": BELT, "slot": "accessories", "rows": 1, "sections": [
                ring(1.04, 0.294), ring(1.04, 0.3), ring(1.0, 0.3), ring(1.0, 0.294),
            ] },
            { "op": "cloth.set", "part": BELT, "fabric": "leather" },
            { "op": "cloth.opening", "part": BELT, "opening": "side",
              "cut": [[0.0, 1.04, 0.15], [0.0, 1.0, 0.15]] },
        ]),
    );
    let belt = &part(&made.document, BELT).mesh;
    let rims = rikka_mesh_build::rims(&belt.to_polymesh());
    assert_eq!(rims.len(), 1, "one strap with one rim around it");
    let over = line(belt, "side-over");
    assert_eq!(over.len(), 4, "{over:?}");
}

#[test]
fn a_cut_that_reaches_no_rim_or_is_no_cloth_is_refused() {
    let cut = json!([
        { "op": "cloth.opening", "part": SKIRT, "opening": "front",
          "cut": [[0.0, 0.85, 0.17], [0.0, 0.85, 0.17]] },
    ]);
    assert!(tried(&skirt(), cut.clone()).is_err());
    let bare = done(
        &skirt(),
        json!([{ "op": "cloth.set", "part": SKIRT, "off": true }]),
    );
    let refused = tried(&bare.document, cut).unwrap_err();
    assert!(refused.reason.contains("cloth.set"), "{}", refused.reason);
}

#[test]
fn holds_bands_and_shape_are_set_and_taken_away() {
    let made = done(
        &skirt(),
        json!([
            { "op": "pose.set", "pose": "sitting-down", "bones": { "leftUpperLeg": [-40, 0, 0] },
              "check": false },
            { "op": "cloth.set", "part": SKIRT, "natural": { "pose": "sitting-down" },
              "fabric": { "like": "silk", "weight": 0.1 } },
            { "op": "cloth.line", "part": SKIRT, "line": "waist", "rim": [0.0, 1.05, 0.1] },
            { "op": "cloth.elastic", "part": SKIRT, "elastic": "band", "line": "waist" },
            { "op": "cloth.hold", "part": SKIRT, "hold": "waist",
              "where": { "box": [[-1, 0.98, -1], [1, 1.2, 1]] }, "how": "cling", "pressure": 90 },
        ]),
    )
    .document;
    let garment = part(&made, SKIRT).definition.garment.clone().unwrap();
    assert_eq!(garment.fabric.friction, Fabric::SILK.friction);
    assert_eq!(garment.fabric.weight, 0.1);
    assert!(matches!(garment.natural, NaturalShape::Posed { .. }));
    assert!(garment.elastics[0].round, "a waist runs all around");
    assert_eq!(
        garment.holds[0].how,
        Holding::Clinging {
            pressure: 90.0,
            peel: 180.0
        }
    );
    let bare = done(
        &made,
        json!([
            { "op": "cloth.remove", "part": SKIRT, "hold": "waist", "elastic": "band" },
            { "op": "cloth.remove", "part": SKIRT, "line": "waist" },
        ]),
    );
    let garment = part(&bare.document, SKIRT).definition.garment.as_ref();
    let garment = garment.unwrap();
    assert!(garment.holds.is_empty() && garment.elastics.is_empty());
}

#[test]
fn detached_faces_take_along_the_bones_only_they_hang_on() {
    let hair = done(
        &figure(),
        json!([
            { "op": "shape.strands", "part": "body/hair", "slot": "hair", "bones": 3, "strands": [
                { "path": [[0.05, 1.7, 0.05], [0.12, 1.6, 0.05], [0.14, 1.3, 0.04]] },
                { "path": [[-0.05, 1.7, 0.05], [-0.12, 1.6, 0.05], [-0.14, 1.3, 0.04]] },
            ] },
        ]),
    );
    let before = part(&hair.document, "body/hair");
    let made = done(
        &hair.document,
        json!([
            { "op": "mesh.detach", "part": "body/hair", "to": "body/lock", "slot": "hair",
              "where": { "piece": [0.14, 1.3, 0.04] } },
        ]),
    );
    let [rest, lock] = ["body/hair", "body/lock"].map(|place| part(&made.document, place));
    assert_eq!(lock.definition.bones.len(), 3);
    assert_eq!(
        rest.definition.bones.len(),
        before.definition.bones.len() - 3
    );
    let joints = &rest.mesh.weights.as_ref().unwrap().joints;
    assert!(
        joints
            .iter()
            .all(|joint| !joint.to_string().contains("lock"))
    );
    let hips = made.document.body.skeleton.bones.iter();
    assert_eq!(hips.filter(|bone| bone.key.as_str() == "hips").count(), 1);
    assert!(made.document.validate().is_empty());
}
