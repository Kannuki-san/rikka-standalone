use std::sync::Arc;

use rikka_humanoid::Anatomy;
use rikka_mmd::Pmx;
use rikka_model_core::glam::{Mat4, Vec3};
use rikka_model_core::{Instance, Model, NodeId, Swings};
use rikka_physics_bones::{BoneDynamics, BoneRig, Environment, REFERENCE_GRAVITY, RigSource};
use rikka_physics_tailor::Wind;
use rikka_rk3d::{Document, Feel, Profile, Swing, SwingKind, Weave};
use rikka_rk3d_convert::{FromModel, Purpose, from_model, to_model};
use rikka_vrm::Vrm;

use crate::support::{AVATAR, MIKU, document, imported};

const RATE: f32 = 60.0;

fn swings(document: &mut Document) -> Vec<&mut Swing> {
    let outfits = document
        .outfits
        .values_mut()
        .map(|outfit| &mut outfit.parts);
    std::iter::once(&mut document.body.parts)
        .chain(outfits)
        .flat_map(|parts| parts.values_mut())
        .flat_map(|part| Arc::make_mut(part).definition.swings.iter_mut())
        .collect()
}

fn shown(document: &Document, purpose: Purpose) -> Model {
    to_model(document, document.info.default_outfit.as_ref(), purpose).expect("a model")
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
fn springs_of_a_vrm_come_back_value_for_value_until_they_are_changed() {
    let original = imported(AVATAR);
    let mut document = document(AVATAR);
    let of = |model: &Model| {
        let bone = &model.extensions.get::<Vrm>().expect("a VRM").spring_bone;
        let mut springs: Vec<(String, Vec<[f32; 4]>)> = bone
            .springs
            .iter()
            .map(|spring| {
                let first = spring.joints[0].node;
                let joints = spring.joints.iter().map(|joint| {
                    [
                        joint.stiffness,
                        joint.drag,
                        joint.gravity_power,
                        joint.hit_radius,
                    ]
                });
                (model.node(first).name.clone(), joints.collect())
            })
            .collect();
        springs.sort_by(|one, other| one.0.cmp(&other.0));
        springs
    };
    let (again, before) = (of(&shown(&document, Purpose::Vrm)), of(&original));
    assert_eq!(again.len(), before.len());
    for ((name, after), (known, before)) in again.iter().zip(&before) {
        assert_eq!(name, known);
        let same = after.iter().zip(before).all(|(after, before)| {
            let values = after.iter().zip(before);
            values
                .into_iter()
                .all(|(after, before)| (after - before).abs() < 1e-6)
        });
        assert!(
            same && after.len() == before.len(),
            "{name}: {after:?} {before:?}"
        );
    }

    let strands = |document: &mut Document| -> usize {
        let swings = swings(document);
        swings.iter().map(|swing| swing.strands.len()).sum()
    };
    let count = original
        .extensions
        .get::<Vrm>()
        .map(|vrm| vrm.spring_bone.springs.len());
    assert_eq!(Some(strands(&mut document)), count);
    assert!(
        swings(&mut document).len() < strands(&mut document),
        "strands that feel alike become one swing"
    );

    for swing in swings(&mut document) {
        swing.feel.hertz.value *= 2.0;
    }
    let changed = of(&shown(&document, Purpose::Vrm));
    let original = of(&original);
    for ((name, after), (_, before)) in changed.iter().zip(&original) {
        let (after, before) = (after[0][0], before[0][0]);
        assert!(
            (2.8..5.5).contains(&(after / before)),
            "{name} gets from {before} to {after}, not four times as stiff"
        );
    }
}

#[test]
fn a_swing_moves_about_as_the_springs_it_was_read_from() {
    let document = document(AVATAR);
    let native = shown(&document, Purpose::View);
    let held = native.extensions.get::<Swings>().expect("swings to show");
    let bones: Vec<String> = held
        .swings
        .iter()
        .flat_map(|swing| &swing.strands)
        .filter_map(|strand| strand.nodes.last())
        .map(|node| native.node(*node).name.clone())
        .collect();
    let mut springs = native.clone();
    springs.extensions.remove::<Swings>();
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
fn a_skirt_gets_bodies_and_joints_that_hold_it_together_in_mmd() {
    let mut document = document(AVATAR);
    let mut held = swings(&mut document);
    let hair = held
        .iter_mut()
        .max_by_key(|swing| swing.strands.len())
        .expect("a swing");
    let strands = hair.strands.len();
    assert!(strands > 2);
    let bones = |weave: Weave, feel: Feel, document: &mut Document| {
        for swing in swings(document) {
            swing.feel = feel.clone();
        }
        let mut held = swings(document);
        let hair = held.iter_mut().max_by_key(|swing| swing.strands.len());
        let hair = hair.expect("a swing");
        hair.weave = weave;

        let model = shown(document, Purpose::Mmd);
        model.extensions.get::<Pmx>().expect("a PMX").clone()
    };
    let feel = SwingKind::Skirt.feel();
    let loose = bones(Weave::Loose, feel.clone(), &mut document);
    let ring = bones(Weave::Loop, feel.clone(), &mut document);
    assert!(ring.joints.len() >= loose.joints.len() + strands);
    let quick = Feel {
        hertz: Profile::from(feel.hertz.value * 2.0),
        ..feel
    };
    let quick = bones(Weave::Loop, quick, &mut document);
    let springs = |pmx: &Pmx| -> f32 {
        let joints = pmx.joints.iter();
        joints.map(|joint| joint.rotation_spring.x).sum()
    };
    assert!(springs(&quick) > springs(&ring) * 1.5);
}

#[test]
fn bodies_made_for_mmd_stay_what_moves_the_model() {
    let document = document(MIKU);
    let model = shown(&document, Purpose::View);
    assert!(model.extensions.get::<Swings>().is_none());
    let anatomy = Anatomy::recognize(&model);
    assert_eq!(
        BoneRig::from_model(&model, &anatomy).source(),
        RigSource::PmxBodies
    );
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
    let kept = shown(&imported.document, Purpose::Vrm);
    let springs = &kept
        .extensions
        .get::<Vrm>()
        .expect("a VRM")
        .spring_bone
        .springs;
    let joint = springs[0].joints[0];
    assert_eq!((joint.gravity_power, joint.stiffness), (3.0, 1.0e4));
}
