use std::sync::Arc;

use rikka_humanoid::Anatomy;
use rikka_model_core::glam::{Mat4, Vec3};
use rikka_model_core::{Instance, Model, NodeId, Swings};
use rikka_physics_bones::{BoneDynamics, BoneRig, Environment, REFERENCE_GRAVITY, RigSource};
use rikka_physics_tailor::Wind;
use rikka_rk3d::{Document, Feel, Swing};
use rikka_rk3d_convert::{FromModel, from_model, to_model};
use rikka_vrm::Vrm;

use crate::support::{AVATAR, MIKU, document, imported};

const RATE: f32 = 60.0;

fn swings(document: &Document) -> Vec<&Swing> {
    document
        .parts()
        .flat_map(|(_, part)| &part.definition.swings)
        .collect()
}

fn shown(document: &Document) -> Model {
    to_model(document, document.info.default_outfit.as_ref()).expect("a model")
}

type Moves = fn(f32) -> Mat4;

/// Sways and turns.
fn shaken(time: f32) -> Mat4 {
    let at = Vec3::new((time * 5.0).sin() * 0.04, (time * 9.0).sin() * 0.01, 0.0);
    Mat4::from_translation(at) * Mat4::from_rotation_y((time * 3.0).sin() * 0.1)
}

/// Goes ahead at one speed.
fn drawn(time: f32) -> Mat4 {
    Mat4::from_translation(Vec3::X * 0.3 * time)
}

/// Where every named bone is, step by step, once the figure has moved for a while.
fn moved(model: Model, source: RigSource, bones: &[String], moves: Moves) -> Vec<Vec<Vec3>> {
    let model = Arc::new(model);
    let rig = Arc::new(BoneRig::from_model(&model, &Anatomy::recognize(&model)));
    assert_eq!(rig.source(), source);
    let nodes: Vec<NodeId> = bones
        .iter()
        .map(|name| {
            let node = model.nodes.iter().position(|node| node.name == *name);
            NodeId(node.expect("a bone of that name") as u32)
        })
        .collect();
    let mut instance = Instance::new(Arc::clone(&model));
    let mut dynamics = BoneDynamics::new(rig, RATE).expect("a simulation");
    dynamics.reset(&mut instance).expect("a reset");
    let mut places = Vec::new();
    for step in 0..360 {
        let time = step as f32 / RATE;
        instance.set_transform(moves(time));
        instance.refresh();
        let environment = Environment {
            gravity: Vec3::NEG_Y * REFERENCE_GRAVITY,
            wind: Wind::CALM,
            clock: f64::from(time),
            held: &[],
            pull: None,
        };
        dynamics.step(&mut instance, &environment).expect("a step");
        let place = |node: &NodeId| instance.world(*node).w_axis.truncate();
        if step >= 180 {
            places.push(nodes.iter().map(place).collect());
        }
    }
    places
}

fn mean(places: &[Vec<Vec3>], others: impl Fn(usize, usize) -> Vec3) -> f32 {
    let steps = places.iter().enumerate().flat_map(|(step, bones)| {
        let bones = bones.iter().enumerate();
        bones.map(move |(bone, at)| (step, bone, *at))
    });
    let (sum, count) = steps.fold((0.0, 0), |(sum, count), (step, bone, at)| {
        (sum + at.distance(others(step, bone)), count + 1)
    });
    sum / count as f32
}

#[test]
fn strands_that_feel_alike_become_one_swing() {
    let document = document(AVATAR);
    let held = swings(&document);
    let strands: usize = held.iter().map(|swing| swing.strands.len()).sum();
    let parts = document.parts().map(|(_, part)| &part.definition.bones);
    let bones: Vec<&str> = std::iter::once(&document.body.skeleton.bones)
        .chain(parts)
        .flatten()
        .map(|bone| bone.name.as_str())
        .collect();
    let model = imported(AVATAR);
    let springs = &model.extensions.get::<Vrm>().unwrap().spring_bone.springs;
    let kept = springs.iter().filter(|spring| {
        let root = &model.node(spring.joints[0].node).name;
        bones.contains(&root.as_str())
    });
    assert_eq!(strands, kept.count());
    assert!(strands < springs.len(), "cloth keeps the springs it had");
    assert!(held.len() < strands);
}

#[test]
fn a_swing_moves_about_as_the_springs_it_was_read_from() {
    let document = document(AVATAR);
    let native = shown(&document);
    let held = native.extensions.get::<Swings>().expect("swings to show");
    let bones: Vec<String> = held
        .swings
        .iter()
        .flat_map(|swing| &swing.strands)
        .filter_map(|strand| strand.nodes.last())
        .map(|node| native.node(*node).name.clone())
        .collect();
    let springs = imported(AVATAR);
    let still = native.world_transforms();
    let rest: Vec<Vec3> = bones
        .iter()
        .filter_map(|name| native.nodes.iter().position(|node| node.name == *name))
        .map(|node| still[node].w_axis.truncate())
        .collect();

    for (moves, most) in [(drawn as Moves, 0.2), (shaken, 0.55)] {
        let wanted = moved(springs.clone(), RigSource::VrmSprings, &bones, moves);
        let made = moved(native.clone(), RigSource::Swings, &bones, moves);
        let swung = mean(&wanted, |_, bone| rest[bone]);
        let apart = mean(&wanted, |step, bone| made[step][bone]);
        assert!(swung > 0.002, "the springs hardly move: {swung}");
        assert!(
            apart < swung * most,
            "bones that swing {swung} m are {apart} m off"
        );
    }
}

#[test]
fn falling_bodies_of_mmd_become_strands() {
    let document = document(MIKU);
    let held = swings(&document);
    assert!(!held.is_empty());
    assert!(held.iter().any(|swing| !swing.colliders.is_empty()));
    let model = shown(&document);
    let anatomy = Anatomy::recognize(&model);
    assert_eq!(
        BoneRig::from_model(&model, &anatomy).source(),
        RigSource::Swings
    );
    let tips: Vec<String> = model
        .extensions
        .get::<Swings>()
        .expect("swings to show")
        .swings
        .iter()
        .flat_map(|swing| &swing.strands)
        .filter_map(|strand| strand.nodes.last())
        .map(|node| model.node(*node).name.clone())
        .collect();
    let places = moved(model, RigSource::Swings, &tips, shaken);
    let first = &places[0];
    let swung = mean(&places, |_, bone| first[bone]);
    assert!(swung > 0.001 && swung < 0.5, "{swung}");
}

#[test]
fn springs_stronger_than_a_swing_may_be_are_still_taken_over() {
    let mut strong = imported(AVATAR);
    let vrm = strong.extensions.get_mut::<Vrm>().expect("a VRM");
    for spring in &mut vrm.spring_bone.springs {
        for joint in &mut spring.joints {
            joint.gravity_power = 3.0;
            joint.stiffness = 1.0e4;
        }
    }
    let imported = from_model(&strong, &FromModel::new("strong")).expect("a document");
    for swing in swings(&imported.document) {
        assert!(swing.feel.hertz.value <= Feel::MOST_HERTZ);
        assert!(swing.feel.gravity.value.abs() <= Feel::MOST_GRAVITY);
    }
}
