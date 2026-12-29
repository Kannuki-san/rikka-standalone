use std::sync::Arc;

use modeler_trial::{Act, Hands, Pull, Rehearsal, Trial};
use rikka_model_core::glam::Vec3;
use rikka_model_core::{HumanBone, Model, NodeId, Swings};
use rikka_rk3d::Document;
use rikka_rk3d_convert::{Purpose, to_model};
use serde_json::{Value, json};

fn dressed() -> Document {
    let figure = modeler_bodies::Body::Female
        .figure("Trial")
        .expect("a body");
    let steps = json!([
        { "op": "rig.body" },
        { "op": "shape.loft", "part": "uniform/skirt", "slot": "bottom", "rows": 9, "sections": [
            { "at": [0.0, 1.0, 0.0], "width": 0.3, "depth": 0.24 },
            { "at": [0.0, 0.6, 0.0], "width": 0.6, "depth": 0.5 },
        ] },
        { "op": "rig.hang", "part": "uniform/skirt", "chains": 10, "bones": 3 },
    ]);
    let Value::Array(steps) = steps else {
        panic!("a list of steps");
    };
    let steps: Vec<modeler_edit::Step> = steps
        .into_iter()
        .map(|step| {
            let Value::Object(mut fields) = step else {
                panic!("a step is an object");
            };
            let op = fields.remove("op").expect("an operation");
            modeler_edit::Step::read(op.as_str().expect("a name"), fields).expect("a step")
        })
        .collect();
    modeler_edit::apply(&figure, &steps, &modeler_edit::Supplies::default())
        .unwrap_or_else(|refusal| panic!("{refusal:?}"))
        .document
}

fn model(document: &Document) -> Arc<Model> {
    let outfit = document.outfits.keys().next();
    Arc::new(to_model(document, outfit, Purpose::View).expect("a model"))
}

fn hem(model: &Model) -> Vec<NodeId> {
    let swings = model.extensions.get::<Swings>().expect("swings");
    let skirt = swings
        .swings
        .iter()
        .find(|swing| swing.name == "uniform/skirt#skirt");
    let strands = &skirt.expect("a skirt").strands;
    let last = strands.iter().filter_map(|strand| strand.nodes.last());
    last.copied().collect()
}

fn place(trial: &Trial, node: NodeId) -> Vec3 {
    let instance = trial.instance();
    let world = instance.transform() * instance.world(node);
    world.w_axis.truncate()
}

#[test]
fn a_skirt_swings_in_every_act_and_comes_to_rest_where_it_was_modelled() {
    let model = model(&dressed());
    let hem = hem(&model);
    let mut trial = Trial::new(Arc::clone(&model)).expect("a trial");
    assert!(trial.swings());
    let hands = Hands::default();
    let still: Vec<Vec3> = hem.iter().map(|node| place(&trial, *node)).collect();
    for act in Act::ALL {
        trial.begin(act);
        for _ in 0..(act.seconds() * 60.0) as usize {
            trial.step(&hands).expect("a step");
            for node in &hem {
                let at = place(&trial, *node);
                assert!(
                    at.is_finite() && at.length() < 3.0,
                    "{act:?} throws it to {at}"
                );
            }
        }
    }
    trial.begin(Act::Stand);
    for _ in 0..600 {
        trial.step(&hands).expect("a step");
    }
    for (node, still) in hem.iter().zip(still) {
        let away = place(&trial, *node).distance(still);
        assert!(away < 0.03, "the hem rests {away} m away");
    }
}

#[test]
fn a_figure_goes_smoothly_from_rest_into_an_act_and_on_to_the_next() {
    let model = model(&dressed());
    let hand = {
        let anatomy = rikka_humanoid::Anatomy::recognize(&model);
        anatomy.node(HumanBone::LeftHand).expect("a hand")
    };
    let mut trial = Trial::new(model).expect("a trial");
    let hands = Hands::default();
    let mut at = place(&trial, hand);
    let mut follow = |trial: &mut Trial, what: &str| {
        for _ in 0..40 {
            trial.step(&hands).expect("a step");
            let now = place(trial, hand);
            let far = now.distance(at);
            assert!(far < 0.15, "{what} throws the hand {far} m in one step");
            at = now;
        }
    };
    follow(&mut trial, "standing");
    trial.begin(Act::Turn);
    follow(&mut trial, "turning");
    trial.begin(Act::Crouch);
    follow(&mut trial, "crouching");
    follow(&mut trial, "going down");
    trial.begin(Act::Stand);
    follow(&mut trial, "standing again");
}

#[test]
fn a_hand_pulls_and_another_feel_takes_over_at_once() {
    let mut document = dressed();
    let before = model(&document);
    let node = hem(&before)[0];
    let mut trial = Trial::new(before).expect("a trial");
    let still = place(&trial, node);
    let hands = Hands {
        pull: Some(Pull {
            node,
            at: Vec3::ZERO,
            to: still + Vec3::new(0.0, 0.1, 0.3),
        }),
        ..Hands::default()
    };
    for _ in 0..60 {
        trial.step(&hands).expect("a step");
    }
    let pulled = place(&trial, node);
    assert!(pulled.distance(still) > 0.08, "{still} to {pulled}");

    let skirt = "uniform/skirt".parse().expect("a part");
    let part = document.part_mut(&skirt).expect("the skirt");
    part.definition.swings[0].feel.damping.value = 0.9;
    assert!(trial.go_on_with(&model(&document)).expect("the same bones"));
    trial.step(&hands).expect("a step");
    let after = place(&trial, node);
    assert!(after.distance(pulled) < 0.02, "{pulled} to {after}");
}

#[test]
fn a_rehearsal_holds_bones_of_the_document_that_really_swing() {
    let document = dressed();
    let outfit = document.outfits.keys().next();
    let rehearsal = Rehearsal::of(&document, outfit).expect("a rehearsal");
    let poses = rehearsal.poses(Act::Walk).expect("poses");
    assert!(poses.len() >= 10, "{}", poses.len());
    let bone = "uniform/skirt#skirt-1-1".parse().expect("a bone");
    let turns: Vec<_> = poses
        .iter()
        .map(|pose| pose.bones[&bone].rotation)
        .collect();
    let widest = turns
        .iter()
        .map(|turn| turn.angle_between(turns[0]))
        .fold(0.0, f32::max);
    assert!(widest > 0.02, "the skirt turns by {widest} only");
}
