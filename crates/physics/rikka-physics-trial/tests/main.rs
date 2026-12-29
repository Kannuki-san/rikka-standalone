use std::sync::Arc;

use rikka_mmd::PmxImporter;
use rikka_model_core::glam::{Quat, Vec3};
use rikka_model_core::{
    Animation, Channel, Curve, HumanBone, Import, Model, NodeId, Registry, Track,
};
use rikka_physics_trial::{Act, Aids, Guides, Hands, Pull, RigSource, Trial};
use rikka_vrm::VrmImporter;

const MIKU: &[u8] = include_bytes!("../../../model/rikka-mmd/assets/mmd/miku.pmx");
const AVATAR: &[u8] = include_bytes!("../../../model/rikka-vrm/assets/avatar.vrm");

fn read(name: &str, bytes: &[u8]) -> Model {
    let registry = Registry::new()
        .with_importer(PmxImporter)
        .with_importer(VrmImporter);
    Import::named_bytes(name, bytes.to_vec(), Arc::new(registry))
        .run()
        .unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn figures() -> [(RigSource, Arc<Model>); 2] {
    [
        (RigSource::PmxBodies, Arc::new(read("miku.pmx", MIKU))),
        (RigSource::VrmSprings, Arc::new(read("avatar.vrm", AVATAR))),
    ]
}

fn place(trial: &Trial, node: NodeId) -> Vec3 {
    let instance = trial.instance();
    (instance.transform() * instance.world(node))
        .w_axis
        .truncate()
}

fn steps(trial: &mut Trial, count: usize, hands: &Hands) {
    for _ in 0..count {
        trial.step(hands).expect("a step");
    }
}

#[test]
fn figures_of_every_format_go_through_every_act() {
    for (source, model) in figures() {
        let mut trial = Trial::new(model).expect("a trial");
        assert_eq!(trial.rig().source(), source);
        assert!(trial.swings() && trial.has_legs());
        for act in Act::ALL {
            trial.begin(act);
            for _ in 0..(act.seconds() * Trial::RATE) as usize {
                steps(&mut trial, 1, &Hands::default());
                let farthest = trial
                    .reached()
                    .flat_map(|bone| bone.ends)
                    .map(|end| end.length())
                    .fold(0.0, f32::max);
                assert!(
                    farthest < 4.0,
                    "{source:?} {act:?} throws a bone {farthest} m"
                );
            }
        }
    }
}

#[test]
fn a_figure_goes_smoothly_from_rest_into_an_act_and_on_to_the_next() {
    for (source, model) in figures() {
        let hand = rikka_humanoid::Anatomy::recognize(&model)
            .node(HumanBone::LeftHand)
            .expect("a hand");
        let mut trial = Trial::new(model).expect("a trial");
        let mut at = place(&trial, hand);
        for act in [Act::Stand, Act::Turn, Act::Crouch, Act::Stand] {
            trial.begin(act);
            for _ in 0..60 {
                steps(&mut trial, 1, &Hands::default());
                let now = place(&trial, hand);
                let far = now.distance(at);
                assert!(far < 0.15, "{source:?} {act:?} throws the hand {far} m");
                at = now;
            }
        }
    }
}

#[test]
fn a_hand_pulls_what_swings_and_lets_it_go_again() {
    for (source, model) in figures() {
        let mut trial = Trial::new(model).expect("a trial");
        steps(&mut trial, 120, &Hands::default());
        let held = trial
            .reached()
            .max_by(|one, other| one.ends[0].y.total_cmp(&other.ends[0].y))
            .expect("a bone that swings");
        let end = held.ends[1];
        let away = |trial: &Trial| {
            let bone = trial.reached().find(|bone| bone.node == held.node);
            bone.expect("the same bone").ends[1].distance(end)
        };
        let pulling = Hands {
            pull: Some(Pull {
                node: held.node,
                at: held.world.inverse().transform_point3(end),
                to: end + Vec3::new(0.1, 0.05, 0.1),
            }),
            ..Hands::default()
        };
        steps(&mut trial, 60, &pulling);
        let pulled = away(&trial);
        assert!(pulled > 0.005, "{source:?} is pulled {pulled} m");
        steps(&mut trial, 300, &Hands::default());
        let rested = away(&trial);
        assert!(
            rested < pulled * 0.5,
            "{source:?}: {pulled} m, then {rested} m"
        );
    }
}

#[test]
fn an_animation_plays_with_everything_swinging_and_goes_on_from_where_it_is_sought() {
    let mut model = read("avatar.vrm", AVATAR);
    let head = rikka_humanoid::Anatomy::recognize(&model)
        .node(HumanBone::Head)
        .expect("a head");
    let rest = model.node(head).transform.rotation;
    let mut nod = Animation::new("nod");
    nod.channels.push(Channel {
        target: head,
        track: Track::Rotation(Curve::linear(
            vec![0.0, 1.0],
            vec![rest, rest * Quat::from_rotation_x(1.0)],
        )),
    });
    model.animations.push(nod);
    let model = Arc::new(model);
    let clip = model.animation_id(0).expect("the animation");
    let turned = |trial: &Trial| {
        trial
            .instance()
            .pose()
            .local(head)
            .rotation
            .angle_between(rest)
    };

    let mut trial = Trial::new(model).expect("a trial");
    trial.play(clip, 0.0).expect("it plays");
    steps(&mut trial, 45, &Hands::default());
    let played = turned(&trial);
    assert!((played - 0.75).abs() < 0.05, "{played}");
    trial.play(clip, 0.25).expect("it goes back");
    assert!((turned(&trial) - 0.25).abs() < 0.02, "{}", turned(&trial));
    trial.begin(Act::Stand);
    steps(&mut trial, 60, &Hands::default());
    assert!(turned(&trial) < 0.02, "{}", turned(&trial));
}

#[test]
fn guides_show_only_what_is_asked_for_and_follow_the_figure() {
    for (source, model) in figures() {
        let mut trial = Trial::new(model).expect("a trial");
        let drawn = |trial: &Trial, bones, shapes| Guides::new(trial, Aids { bones, shapes });
        assert!(drawn(&trial, false, false).points().is_empty());
        for (bones, shapes) in [(true, false), (false, true)] {
            let guides = drawn(&trial, bones, shapes);
            assert!(!guides.points().is_empty(), "{source:?}");
            assert_eq!(guides.points().len(), guides.colors().len());
            assert!(guides.points().iter().all(|point| point.is_finite()));
        }
        let before = drawn(&trial, true, true);
        trial.begin(Act::Turn);
        steps(&mut trial, 30, &Hands::default());
        assert_ne!(before.points(), drawn(&trial, true, true).points());
    }
}

#[test]
fn another_version_with_the_same_bones_goes_on_where_the_first_one_was() {
    for (source, model) in figures() {
        let mut before = Trial::new(Arc::clone(&model)).expect("a trial");
        before.begin(Act::Turn);
        steps(&mut before, 45, &Hands::default());
        let hips = rikka_humanoid::Anatomy::recognize(&model)
            .node(HumanBone::Hips)
            .expect("hips");
        let (was, stood) = (place(&before, hips), before.instance().transform());

        let mut after = Trial::new(Arc::new((*model).clone())).expect("a trial");
        assert!(after.carry_on(before).expect("the same bones"));
        assert_eq!(after.instance().transform(), stood, "{source:?}");
        steps(&mut after, 1, &Hands::default());
        assert!(place(&after, hips).distance(was) < 0.05, "{source:?}");

        let mut renamed = (*model).clone();
        renamed.nodes[hips.index()].name.push('x');
        let mut renamed = Trial::new(Arc::new(renamed)).expect("a trial");
        assert!(!renamed.carry_on(after).expect("other bones"), "{source:?}");
    }
}
