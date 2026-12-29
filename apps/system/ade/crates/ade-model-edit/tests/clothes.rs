use ade_model_figure::{Bones, worn};
use rikka_rk3d::{ElementRef, Key};
use serde_json::json;

use crate::support::{done, figure, part, tried};

fn weight(document: &rikka_rk3d::Document, place: &str, bone: &str, near: [f32; 3]) -> f32 {
    let mesh = &part(document, place).mesh;
    let near = glam::Vec3::from(near);
    let point = (0..mesh.point_count())
        .min_by(|&a, &b| {
            let distance = |point: usize| mesh.positions[point].distance(near);
            distance(a).total_cmp(&distance(b))
        })
        .unwrap();
    let weights = mesh.weights.as_ref().unwrap();
    let bone: ElementRef = bone.parse().unwrap();
    weights
        .row(point)
        .filter(|(joint, _)| weights.joints[usize::from(*joint)] == bone)
        .map(|(_, weight)| weight)
        .sum()
}

#[test]
fn a_shirt_over_the_skin_moves_like_the_skin() {
    let made = done(
        &figure(),
        json!([
            { "op": "shape.cover", "part": "uniform/shirt", "from": "body/skin", "slot": "top",
              "where": { "box": [[-1.0, 1.0, -1.0], [1.0, 1.4, 1.0]] }, "gap": 0.006 },
            { "op": "fit.clear", "part": "uniform/shirt" },
        ]),
    );
    let document = &made.document;
    let near = [0.16, 1.4, 0.0];
    let skin = weight(document, "body/skin", "body#chest", near);
    let shirt = weight(document, "uniform/shirt", "body#chest", near);
    assert!((skin - shirt).abs() < 0.05, "{skin} {shirt}");
    let outfit = Key::new("uniform").unwrap();
    assert_eq!(worn(document, Some(&outfit)).unwrap().len(), 3);
    assert!(
        made.notes.iter().any(|note| note.contains("is clear in")),
        "{:?}",
        made.notes
    );
}

#[test]
fn a_shirt_inside_the_body_comes_out() {
    let sunk = done(
        &figure(),
        json!([
            { "op": "shape.loft", "part": "uniform/shirt", "slot": "top", "rows": 9, "sections": [
                { "at": [0.0, 1.0, 0.0], "width": 0.24, "depth": 0.15 },
                { "at": [0.0, 1.4, 0.0], "width": 0.27, "depth": 0.17 },
            ] },
        ]),
    );
    let made = done(
        &sunk.document,
        json!([{ "op": "fit.clear", "part": "uniform/shirt", "gap": 0.003 }]),
    );
    let width = |document: &rikka_rk3d::Document| {
        let positions = &part(document, "uniform/shirt").mesh.positions;
        positions.iter().map(|at| at.x).fold(0.0, f32::max)
    };
    assert!(width(&made.document) > width(&sunk.document) + 0.005);
    assert!(
        made.notes[0].contains("is clear in 6 poses"),
        "{:?}",
        made.notes
    );
}

#[test]
fn a_skirt_hangs_on_chains_below_the_hips() {
    let made = done(
        &figure(),
        json!([
            { "op": "shape.loft", "part": "uniform/skirt", "slot": "bottom", "rows": 9, "sections": [
                { "at": [0.0, 1.05, 0.0], "width": 0.3, "depth": 0.2 },
                { "at": [0.0, 0.6, 0.0], "width": 0.6, "depth": 0.5 },
            ] },
            { "op": "rig.collider", "collider": "thigh-left", "bone": "leftUpperLeg",
              "from": [0.08, 0.85, 0.0], "to": [0.08, 0.5, 0.0], "radius": 0.07 },
            { "op": "rig.hang", "part": "uniform/skirt", "chains": 8, "bones": 3 },
            { "op": "fit.hide", "part": "uniform/skirt", "reach": 0.4 },
        ]),
    );
    let skirt = part(&made.document, "uniform/skirt");
    assert_eq!(skirt.definition.bones.len(), 24);
    let [swing] = skirt.definition.swings.as_slice() else {
        panic!("a skirt swings as one");
    };
    assert_eq!(
        (swing.strands.len(), swing.weave),
        (8, rikka_rk3d::Weave::Loop)
    );
    assert!(!swing.colliders.is_empty());
    assert!(
        weight(
            &made.document,
            "uniform/skirt",
            "body#hips",
            [0.15, 1.05, 0.0]
        ) > 0.9
    );
    let hem = weight(
        &made.document,
        "uniform/skirt",
        "uniform/skirt#skirt-1-3",
        [0.0, 0.6, 0.25],
    );
    assert!(hem > 0.4, "{hem}");
    assert!(!skirt.definition.covers.hide.is_empty());
}

#[test]
fn strands_swing_on_their_own_bones_on_both_sides() {
    let made = done(
        &figure(),
        json!([
            { "op": "shape.strands", "part": "body/hair", "slot": "hair", "mirror": true, "bones": 3,
              "strands": [{ "path": [[0.05, 1.7, 0.05], [0.12, 1.6, 0.05], [0.14, 1.3, 0.04]] }] },
        ]),
    );
    let hair = part(&made.document, "body/hair");
    assert_eq!(hair.definition.swings.len(), 1);
    assert_eq!(hair.definition.swings[0].strands.len(), 2);
    let bones = Bones::of(&made.document);
    let tip = bones.named("hair-2-3", None).unwrap();
    assert!(bones.get(&tip).unwrap().head().x < 0.0);
    assert!(
        weight(
            &made.document,
            "body/hair",
            &tip.to_string(),
            [-0.14, 1.3, 0.04]
        ) > 0.9
    );
}

#[test]
fn a_removed_bone_leaves_its_weights_to_its_parent() {
    let made = done(
        &figure(),
        json!([{ "op": "rig.remove", "bone": "left-shin" }]),
    );
    let foot = weight(
        &made.document,
        "body/legs",
        "body#left-thigh",
        [0.08, 0.05, 0.0],
    );
    assert!((foot - 1.0).abs() < 1e-4);
}

#[test]
fn moving_a_bone_leaves_what_hangs_on_it_in_place() {
    let made = done(
        &figure(),
        json!([{ "op": "rig.bone", "bone": "left-thigh", "at": [0.1, 0.95, 0.01] }]),
    );
    let bones = Bones::of(&made.document);
    let shin = bones
        .get(&bones.named("left-shin", None).unwrap())
        .unwrap()
        .head();
    assert!(
        shin.distance(glam::Vec3::new(0.08, 0.5, 0.0)) < 1e-5,
        "{shin}"
    );
}

#[test]
fn a_refused_step_says_which_and_why() {
    let refused = tried(
        &figure(),
        json!([
            { "op": "part.set", "part": "body/skin", "name": "Skin" },
            { "op": "mesh.smooth", "part": "body/skin", "where": "cheeks" },
        ]),
    )
    .unwrap_err();
    assert_eq!(refused.step, Some(1));
    assert!(refused.reason.contains("cheeks"), "{}", refused.reason);
    let fields = json!({ "part": "body/skin", "where": { "ball": [0.0, 1.0] } });
    let serde_json::Value::Object(fields) = fields else {
        unreachable!()
    };
    let error = ade_model_edit::Step::read("mesh.delete", fields).unwrap_err();
    assert!(error.starts_with("`where`"), "{error}");
}

#[test]
fn a_hanging_skirt_keeps_its_form_when_it_is_cleared() {
    let steps = |clear: bool| {
        let mut steps = json!([
            { "op": "shape.loft", "part": "uniform/skirt", "slot": "bottom", "rows": 9, "sections": [
                { "at": [0.0, 1.05, 0.0], "width": 0.32, "depth": 0.24 },
                { "at": [0.0, 0.6, 0.0], "width": 0.5, "depth": 0.4 },
            ] },
            { "op": "rig.hang", "part": "uniform/skirt", "chains": 8, "bones": 3 },
        ]);
        if clear {
            let steps = steps.as_array_mut().unwrap();
            steps.push(json!({ "op": "fit.clear", "part": "uniform/skirt" }));
        }
        done(&figure(), steps).document
    };
    let (before, after) = (steps(false), steps(true));
    let positions = |document| part(document, "uniform/skirt").mesh.positions.to_vec();
    let moved = positions(&before)
        .iter()
        .zip(positions(&after))
        .map(|(before, after)| before.distance(after))
        .fold(0.0, f32::max);
    assert!(moved < 0.02, "sitting must not bulge the skirt: {moved}");
}

#[test]
fn a_swing_keeps_the_values_nobody_asked_to_change() {
    let document = done(
        &figure(),
        json!([
            { "op": "shape.strands", "part": "body/hair", "slot": "hair", "bones": 2,
              "strands": [{ "path": [[0.05, 1.7, 0.05], [0.12, 1.6, 0.05], [0.14, 1.3, 0.04]] }] },
            { "op": "rig.collider", "collider": "skull", "bone": "head", "from": [0, 1.6, 0], "radius": 0.1 },
        ]),
    )
    .document;
    let swing =
        |document: &rikka_rk3d::Document| part(document, "body/hair").definition.swings[0].clone();
    let before = swing(&document);
    let made = done(
        &document,
        json!([
            { "op": "rig.swing", "part": "body/hair", "colliders": ["skull"] },
            { "op": "rig.swing", "part": "body/hair", "hertz": [3.0, 1.5],
              "limit": { "hinge": 30, "turn": [0, 45, 0] } },
            { "op": "rig.swing", "part": "body/hair", "limit": { "hinge": 40 } },
        ]),
    );
    let after = swing(&made.document);
    assert_eq!(after.colliders.len(), 1);
    assert_eq!(
        (after.feel.hertz.at(0.0), after.feel.hertz.at(1.0)),
        (3.0, 1.5)
    );
    assert!(matches!(
        after.limit.as_ref().map(|limit| &limit.range),
        Some(rikka_rk3d::SwingRange::Hinge { .. })
    ));
    let turned = after.limit.as_ref().expect("a limit").rotation;
    let asked = glam::Quat::from_rotation_y(45f32.to_radians());
    assert!(turned.angle_between(asked) < 1e-3, "{turned}");
    let restored = rikka_rk3d::Swing {
        colliders: before.colliders.clone(),
        limit: before.limit.clone(),
        feel: rikka_rk3d::Feel {
            hertz: before.feel.hertz.clone(),
            ..after.feel.clone()
        },
        ..after
    };
    assert_eq!(restored, before);

    let made = done(
        &made.document,
        json!([{ "op": "rig.swing", "part": "body/hair", "like": "tail", "limit": 180 }]),
    );
    let after = swing(&made.document);
    assert_eq!(after.feel, rikka_rk3d::SwingKind::Tail.feel());
    assert!(after.limit.is_none());
}

#[test]
fn bones_that_are_there_swing_with_all_that_hangs_from_them() {
    let made = done(
        &figure(),
        json!([
            { "op": "shape.strands", "part": "body/hair", "slot": "hair", "bones": 3,
              "strands": [{ "path": [[0.05, 1.7, 0.05], [0.12, 1.6, 0.05], [0.14, 1.3, 0.04]] }] },
            { "op": "rig.bone", "part": "body/hair", "bone": "twig", "parent": "hair-1-1",
              "at": [0.2, 1.6, 0.05], "tail": [0.25, 1.5, 0.05] },
            { "op": "rig.sway", "part": "body/hair", "name": "lock", "bones": ["hair-1-1"], "like": "ribbon" },
        ]),
    );
    let hair = part(&made.document, "body/hair");
    let [swing] = hair.definition.swings.as_slice() else {
        panic!("bones swing in one swing only");
    };
    let lengths: Vec<usize> = swing.strands.iter().map(Vec::len).collect();
    assert_eq!((swing.key.as_str(), lengths), ("lock", vec![3, 1]));
    assert_eq!(swing.feel, rikka_rk3d::SwingKind::Ribbon.feel());

    let made = done(
        &made.document,
        json!([{ "op": "rig.sway", "part": "body/hair", "name": "end", "bones": ["hair-1-3"] }]),
    );
    let hair = part(&made.document, "body/hair");
    let held: Vec<(&str, Vec<usize>)> = hair
        .definition
        .swings
        .iter()
        .map(|swing| {
            let lengths = swing.strands.iter().map(Vec::len);
            (swing.key.as_str(), lengths.collect())
        })
        .collect();
    assert_eq!(held, [("lock", vec![2, 1]), ("end", vec![1])]);
    let last = hair.definition.bones.iter();
    let last = last.clone().find(|bone| bone.key.as_str() == "hair-1-2");
    assert!(last.expect("a bone").tail.is_some(), "it swings no more");
}

#[test]
fn a_part_copied_into_a_new_outfit_makes_the_outfit() {
    let made = done(
        &figure(),
        json!([{ "op": "part.copy", "part": "body/skin", "to": "suit/skin" }]),
    );
    let outfit = &made.document.outfits["suit"];
    assert!(outfit.parts.contains_key("skin"));
}
