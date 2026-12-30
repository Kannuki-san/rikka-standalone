use std::sync::Arc;

use rikka_model_core::glam::{Mat4, Quat, Vec3};
use rikka_model_core::{
    ColliderShape, Extension, Feel, Model, ModelBuilder, NodeId, Profile, RigFacts, Strand, Swing,
    SwingCollider, SwingKind, SwingLimit, SwingRange, Swings, Weave,
};
use rikka_physics_bones::{BoneDynamics, Pull, RigSource};

use crate::support::{RATE, Run, node, rig_of};

const BONE: f32 = 0.1;

#[derive(Clone)]
struct Swinging(Vec<NodeId>);

impl Extension for Swinging {
    const NAME: &'static str = "swinging";

    fn describe_rig(&self, facts: &mut RigFacts) {
        facts.swinging.extend(&self.0);
    }
}

fn weightless() -> Feel {
    Feel {
        hertz: Profile::from(2.0),
        damping: Profile::from(0.0),
        gravity: Profile::from(0.0),
        air: Profile::from(0.0),
        ..Feel::default()
    }
}

struct Figure {
    model: Arc<Model>,
    root: NodeId,
    strands: Vec<Vec<NodeId>>,
}

impl Figure {
    /// Strands of `count` bones that start at `roots` and run along `along`.
    fn new(
        roots: &[Vec3],
        along: Vec3,
        count: usize,
        describe: impl FnOnce(NodeId, &mut Swing, &mut Vec<SwingCollider>),
    ) -> Figure {
        let mut builder = ModelBuilder::new();
        let root = builder.add_node(node("root", None, Vec3::new(0.0, 1.5, 0.0)));
        let mut strands = Vec::new();
        for (strand, at) in roots.iter().enumerate() {
            let mut nodes: Vec<NodeId> = Vec::new();
            for bone in 0..count {
                let parent = nodes.last().copied().unwrap_or(root);
                let offset = match bone {
                    0 => *at,
                    _ => along * BONE,
                };
                let name = format!("strand{strand}-{bone}");
                nodes.push(builder.add_node(node(&name, Some(parent), offset)));
            }
            strands.push(nodes);
        }
        let mut model = builder.finish().expect("strands are a model");
        let mut swing = Swing {
            strands: strands
                .iter()
                .map(|nodes| Strand {
                    nodes: nodes.clone(),
                    tail: Some(along * BONE),
                })
                .collect(),
            radius: Profile::from(0.01),
            feel: weightless(),
            ..Swing::default()
        };
        let mut colliders = Vec::new();
        describe(root, &mut swing, &mut colliders);
        model.extensions.insert(Swings {
            swings: vec![swing],
            colliders,
        });
        Figure {
            model: Arc::new(model),
            root,
            strands,
        }
    }

    fn hanging(count: usize, describe: impl FnOnce(&mut Swing)) -> Figure {
        Figure::new(&[Vec3::ZERO], Vec3::NEG_Y, count, |_, swing, _| {
            describe(swing)
        })
    }

    fn run(&self) -> Run {
        Run::new(Arc::clone(&self.model))
    }

    fn last(&self) -> NodeId {
        let strand = &self.strands[0];
        strand[strand.len() - 1]
    }
}

fn tip(run: &Run, node: NodeId, along: Vec3) -> Vec3 {
    run.instance
        .transform()
        .transform_point3(run.instance.world(node).transform_point3(along * BONE))
}

#[test]
fn a_bone_swings_as_often_as_its_feel_says() {
    for hertz in [1.0, 2.0, 4.0] {
        let figure = Figure::hanging(1, |swing| swing.feel.hertz = Profile::from(hertz));
        let mut run = figure.run();
        run.move_to(Vec3::new(0.01, 0.0, 0.0));
        let mut crossings = Vec::new();
        let mut before = -1.0;
        for step in 0..(RATE as usize * 4) {
            run.step(&[]);
            let lag = tip(&run, figure.last(), Vec3::NEG_Y).x - 0.01;
            if (lag > 0.0) != (before > 0.0) {
                crossings.push(step as f32 / RATE);
            }
            before = lag;
        }
        let spans = (crossings.len() - 1) as f32;
        let measured = spans * 0.5 / (crossings[crossings.len() - 1] - crossings[0]);
        assert!(
            (measured / hertz - 1.0).abs() < 0.05,
            "a bone of {hertz} Hz swings {measured} times a second"
        );
    }
}

#[test]
fn support_decides_whether_a_strand_keeps_its_modelled_shape() {
    let sag = |support: f32| {
        let figure = Figure::new(&[Vec3::ZERO], Vec3::X, 4, |_, swing, _| {
            swing.feel = Feel {
                support: Profile::from(support),
                hertz: Profile::from(1.0),
                damping: Profile::from(1.0),
                ..Feel::default()
            };
        });
        let mut run = figure.run();
        let rest = tip(&run, figure.last(), Vec3::X);
        run.steps(300);
        rest.y - tip(&run, figure.last(), Vec3::X).y
    };
    let (held, half, free) = (sag(1.0), sag(0.5), sag(0.0));
    assert!(held.abs() < 0.001, "a held strand sinks by {held}");
    assert!(half > 0.02 && free > half + 0.02, "{half} and {free}");
}

#[test]
fn every_feel_settles_where_it_should_after_a_shove() {
    for kind in SwingKind::ALL {
        let figure = Figure::hanging(5, |swing| {
            swing.feel = kind.feel();
            swing.limit = kind.limit();
        });
        let mut run = figure.run();
        for step in 0..30 {
            run.move_to(Vec3::new(0.02 * step as f32, 0.0, 0.0));
            run.step(&[]);
        }
        let swung = run.largest_lag();
        assert!(swung > 0.0005, "{kind:?} does not swing: {swung}");
        run.steps(600);
        let left = run.largest_lag();
        assert!(left < 0.003, "{kind:?} rests {left} m away");
        assert!(run.dynamics.motion() < 0.01, "{kind:?} never rests");
    }
}

#[test]
fn heavy_bones_on_a_light_one_stay_where_they_hang() {
    let mut builder = ModelBuilder::new();
    let root = builder.add_node(node("root", None, Vec3::new(0.0, 1.5, 0.0)));
    let light = builder.add_node(node("light", Some(root), Vec3::ZERO));
    let strand = |nodes: Vec<NodeId>, length: f32| Strand {
        nodes,
        tail: Some(Vec3::NEG_Y * length),
    };
    let mut heavy = Vec::new();
    for side in [-0.06, -0.03, 0.03, 0.06] {
        let upper = builder.add_node(node("upper", Some(light), Vec3::new(side, 0.0, 0.05)));
        let lower = builder.add_node(node("lower", Some(upper), Vec3::new(0.0, -0.02, 0.0)));
        heavy.push(strand(vec![upper, lower], 0.01));
    }
    let mut model = builder.finish().expect("strands are a model");
    let swing = |strands: Vec<Strand>, kind: SwingKind| Swing {
        name: format!("{kind:?}"),
        strands,
        radius: Profile::from(0.01),
        feel: kind.feel(),
        ..Swing::default()
    };
    model.extensions.insert(Swings {
        swings: vec![
            swing(vec![strand(vec![light], 0.02)], SwingKind::Ribbon),
            swing(heavy, SwingKind::Flesh),
        ],
        colliders: Vec::new(),
    });
    let mut run = Run::new(Arc::new(model));
    for step in 0..240 {
        run.move_to(Vec3::new(0.05 * (step as f32 * 0.2).sin(), 0.0, 0.0));
        run.step(&[]);
        let lag = run.largest_lag();
        assert!(lag < 0.2, "a bone is {lag} m away in step {step}");
    }
}

#[test]
fn a_strand_rides_along_as_far_as_it_is_carried() {
    let lag = |carried: f32| {
        let figure = Figure::hanging(3, |swing| swing.feel.carried = Profile::from(carried));
        let mut run = figure.run();
        for step in 1..=20 {
            run.move_to(Vec3::new(0.02 * step as f32, 0.0, 0.0));
            run.step(&[]);
        }
        run.largest_lag()
    };
    let (none, half, whole) = (lag(0.0), lag(0.5), lag(1.0));
    assert!(whole < 0.001, "a carried strand lags by {whole}");
    assert!(none > half * 1.3 && half > 0.005, "{none} and {half}");
}

#[test]
fn colliders_keep_strands_out_or_in() {
    let ball = |center: Vec3, radius: f32, inside: bool| {
        Figure::new(&[Vec3::ZERO], Vec3::NEG_Y, 3, |root, swing, colliders| {
            swing.feel.damping = Profile::from(0.5);
            swing.colliders = vec![0];
            colliders.push(SwingCollider {
                node: root,
                shape: ColliderShape::Sphere { center, radius },
                inside,
            });
        })
    };
    let apart = ball(Vec3::new(0.12, -0.25, 0.0), 0.08, false);
    let mut run = apart.run();
    let mut nearest = f32::MAX;
    for step in 0..120 {
        run.move_to(Vec3::new((step as f32 * 0.1).sin() * 0.3, 0.0, 0.0));
        run.step(&[]);
        let center = run.shown(apart.root) + Vec3::new(0.12, -0.25, 0.0);
        nearest = nearest.min(tip(&run, apart.last(), Vec3::NEG_Y).distance(center));
    }
    assert!(nearest > 0.08, "the tip comes within {nearest} of the ball");

    let within = ball(Vec3::new(0.0, -0.2, 0.0), 0.22, true);
    let mut run = within.run();
    let mut farthest: f32 = 0.0;
    for step in 0..120 {
        run.move_to(Vec3::new((step as f32 * 0.1).sin() * 0.3, 0.0, 0.0));
        run.step(&[]);
        let center = run.shown(within.root) + Vec3::new(0.0, -0.2, 0.0);
        farthest = farthest.max(tip(&run, within.last(), Vec3::NEG_Y).distance(center));
    }
    assert!(farthest < 0.24, "the tip gets {farthest} away");
}

/// A figure with an arm that sticks out above a strand and hangs down past it in a pose.
fn beside_an_arm() -> (Arc<Model>, NodeId, NodeId) {
    let mut builder = ModelBuilder::new();
    let root = builder.add_node(node("root", None, Vec3::new(0.0, 1.5, 0.0)));
    let arm = builder.add_node(node("arm", Some(root), Vec3::ZERO));
    let mut nodes: Vec<NodeId> = Vec::new();
    for bone in 0..4 {
        let (parent, at) = match nodes.last() {
            Some(last) => (*last, Vec3::new(0.05, -BONE, 0.0)),
            None => (root, Vec3::new(0.1, -0.1, 0.0)),
        };
        nodes.push(builder.add_node(node(&format!("strand{bone}"), Some(parent), at)));
    }
    let last = nodes[3];
    let mut model = builder.finish().expect("an arm and a strand are a model");
    model.extensions.insert(Swings {
        swings: vec![Swing {
            strands: vec![Strand {
                nodes,
                tail: Some(Vec3::new(0.05, -BONE, 0.0)),
            }],
            radius: Profile::from(0.01),
            colliders: vec![0],
            ..Swing::default()
        }],
        colliders: vec![SwingCollider {
            node: arm,
            shape: ColliderShape::Capsule {
                start: Vec3::new(0.2, 0.0, 0.0),
                end: Vec3::new(0.6, 0.0, 0.0),
                radius: 0.04,
            },
            inside: false,
        }],
    });
    (Arc::new(model), arm, last)
}

#[test]
fn a_pose_to_begin_in_pushes_strands_aside() {
    let (model, arm, last) = beside_an_arm();
    let mut run = Run::new(model);
    let down = Quat::from_rotation_z(-80f32.to_radians());
    run.instance
        .pose_mut()
        .local_mut(arm)
        .expect("the arm")
        .rotation = down;
    let place = Mat4::from_rotation_translation(Quat::from_rotation_y(2.0), Vec3::X * 3.0);
    run.instance.set_transform(place);
    run.instance.refresh();
    run.dynamics.reset(&mut run.instance).expect("a reset");
    assert_eq!(run.instance.transform(), place);
    for _ in 0..60 {
        let tip = run.instance.world(last).w_axis.truncate() - Vec3::Y * 1.5;
        let along = down * Vec3::X;
        let inwards = Vec3::new(along.y, -along.x, 0.0);
        assert!(
            tip.dot(inwards) > 0.03,
            "the strand hangs outside the arm, at {tip}"
        );
        run.step(&[]);
    }
}

#[test]
fn a_figure_that_turns_at_once_takes_its_strands_along() {
    let figure = Figure::hanging(5, |swing| swing.feel = SwingKind::LongHair.feel());
    let mut run = figure.run();
    run.steps(120);
    let still = run.largest_lag();
    run.instance
        .set_transform(Mat4::from_rotation_x(std::f32::consts::PI * 0.5));
    run.step(&[]);
    assert!(run.largest_lag() < still + 0.02, "{}", run.largest_lag());
    assert!(run.dynamics.motion() < 0.5, "{}", run.dynamics.motion());
}

#[test]
fn limits_hold_in_every_direction() {
    let narrow = 20f32.to_radians();
    let ranges = [
        SwingRange::Cone {
            angle: Profile::from(narrow),
        },
        SwingRange::Hinge {
            angle: Profile::from(narrow),
        },
        SwingRange::Spherical {
            pitch: Profile::from(narrow),
            yaw: Profile::from(narrow),
        },
    ];
    for range in ranges {
        for push in [Vec3::X, Vec3::Z, Vec3::NEG_X] {
            let figure = Figure::hanging(1, |swing| {
                swing.limit = Some(SwingLimit {
                    range: range.clone(),
                    rotation: Quat::IDENTITY,
                });
            });
            let mut run = figure.run();
            let bone = figure.last();
            let mut widest: f32 = 0.0;
            let mut aside: f32 = 0.0;
            for _ in 0..90 {
                run.pull = Some(Pull {
                    node: bone,
                    at: Vec3::NEG_Y * BONE,
                    to: run.shown(bone) + push,
                });
                run.step(&[]);
                let toward = tip(&run, bone, Vec3::NEG_Y) - run.shown(bone);
                widest = widest.max(toward.angle_between(Vec3::NEG_Y));
                aside = aside.max(toward.x.abs() / BONE);
            }
            assert!(widest < narrow + 0.06, "{range:?} opens to {widest}");
            match (&range, push.x == 0.0) {
                (SwingRange::Hinge { .. }, false) => assert!(aside < 0.05, "{aside}"),
                _ => assert!(widest > narrow * 0.7, "{range:?} stops at {widest}"),
            }
        }
    }
}

#[test]
fn a_woven_ring_keeps_together_where_loose_strands_part() {
    let roots: Vec<Vec3> = (0..8)
        .map(|strand| Quat::from_rotation_y(strand as f32 * std::f32::consts::FRAC_PI_4) * Vec3::X)
        .map(|out| out * 0.1)
        .collect();
    let widest = |weave: Weave| {
        let figure = Figure::new(&roots, Vec3::NEG_Y, 3, |_, swing, _| {
            swing.weave = weave;
            swing.feel.damping = Profile::from(0.5);
        });
        let mut run = figure.run();
        let last = |strand: usize| figure.strands[strand][2];
        run.pull = Some(Pull {
            node: last(0),
            at: Vec3::ZERO,
            to: run.shown(last(0)) + Vec3::new(0.15, 0.05, 0.0),
        });
        run.steps(120);
        let beside = |strand: usize| {
            let gap = |node: fn(&Run, NodeId) -> Vec3| {
                node(&run, last(strand)).distance(node(&run, last((strand + 1) % 8)))
            };
            gap(Run::shown) / gap(Run::animated)
        };
        (0..8).map(beside).fold(0.0, f32::max)
    };
    let (loose, ring) = (widest(Weave::Loose), widest(Weave::Loop));
    assert!(loose > 1.4, "loose strands open to {loose}");
    assert!(ring < 1.25, "woven strands open to {ring}");
}

#[test]
fn bones_get_longer_only_as_far_as_they_may() {
    let reach = |stretch: f32| {
        let figure = Figure::hanging(2, |swing| swing.feel.stretch = Profile::from(stretch));
        let mut run = figure.run();
        run.pull = Some(Pull {
            node: figure.last(),
            at: Vec3::ZERO,
            to: run.shown(figure.last()) - Vec3::Y,
        });
        run.steps(120);
        run.shown(figure.strands[0][0])
            .distance(run.shown(figure.last()))
            / BONE
    };
    let (stiff, soft) = (reach(0.0), reach(0.5));
    assert!((stiff - 1.0).abs() < 0.03, "a stiff bone gets {stiff} long");
    assert!((1.3..1.55).contains(&soft), "a soft bone gets {soft} long");
}

#[test]
fn a_retuned_rig_swings_on_from_where_it_was() {
    let figure = Figure::hanging(3, |_| {});
    let mut run = figure.run();
    run.move_to(Vec3::new(0.1, 0.0, 0.0));
    run.steps(5);
    let mut same = figure.run();
    same.move_to(Vec3::new(0.1, 0.0, 0.0));
    same.steps(6);

    let mut model = Model::clone(&figure.model);
    let swings = model.extensions.get_mut::<Swings>().expect("the swings");
    swings.swings[0].feel.hertz = Profile::from(2.2);
    run.dynamics
        .retune(rig_of(&model), &mut run.instance)
        .expect("another rig");
    run.step(&[]);
    let apart = run.shown(figure.last()).distance(same.shown(figure.last()));
    assert!(apart < 0.005, "another feel throws it {apart} away");
    assert!(run.largest_lag() > 0.01, "it forgets that it swung");
}

#[test]
fn what_joins_a_run_begins_where_the_figure_is() {
    let whole = Figure::new(
        &[Vec3::ZERO, Vec3::X * 0.2],
        Vec3::NEG_Y,
        3,
        |root, swing, colliders| {
            swing.colliders = vec![0];
            colliders.push(SwingCollider {
                node: root,
                shape: ColliderShape::Sphere {
                    center: Vec3::new(0.0, -1.4, 0.0),
                    radius: 0.05,
                },
                inside: false,
            });
        },
    );
    let mut fewer = Model::clone(&whole.model);
    let swings = fewer.extensions.get_mut::<Swings>().expect("the swings");
    swings.swings[0].strands.pop();
    swings.swings[0].colliders.clear();
    let mut run = Run::new(Arc::clone(&whole.model));
    run.dynamics
        .retune(rig_of(&fewer), &mut run.instance)
        .expect("fewer strands");
    run.steps(30);
    run.dynamics
        .retune(rig_of(&whole.model), &mut run.instance)
        .expect("all strands");
    for _ in 0..30 {
        run.step(&[]);
        assert!(run.largest_lag() < 0.01, "{}", run.largest_lag());
    }
}

#[test]
fn held_bones_go_on_from_where_the_animation_took_them() {
    let figure = Figure::hanging(3, |swing| swing.feel.damping = Profile::from(1.0));
    let mut run = figure.run();
    let strand = &figure.strands[0];
    let half = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    for step in 1..=60 {
        let turn = Quat::IDENTITY.slerp(half, step as f32 / 60.0);
        run.instance
            .pose_mut()
            .local_mut(strand[0])
            .expect("a bone")
            .rotation = turn;
        run.step(&strand[..2]);
    }
    run.step(&[]);
    assert!(run.largest_lag() < 0.02, "{}", run.largest_lag());
}

#[test]
fn beginning_anew_gives_the_same_whatever_was_before() {
    let (model, arm, last) = beside_an_arm();
    let mut model = Model::clone(&model);
    let swings = model.extensions.get_mut::<Swings>().expect("the swings");
    swings.swings[0].feel.support = Profile::from(0.0);
    let model = Arc::new(model);
    let begun = |steps: usize| {
        let mut run = Run::new(Arc::clone(&model));
        run.steps(steps);
        run.instance
            .pose_mut()
            .local_mut(arm)
            .expect("the arm")
            .rotation = Quat::from_rotation_z(-0.5);
        run.instance.refresh();
        run.dynamics.reset(&mut run.instance).expect("a reset");
        run.shown(last)
    };
    let apart = begun(0).distance(begun(90));
    assert!(apart < 1e-3, "{apart}");
}

#[test]
fn equal_runs_swing_equally() {
    let ends = || {
        let figure = Figure::hanging(6, |swing| swing.feel = SwingKind::LongHair.feel());
        let mut run = figure.run();
        for step in 0..100 {
            run.move_to(Vec3::new((step as f32 * 0.2).sin() * 0.2, 0.0, 0.0));
            run.step(&[]);
        }
        run.shown(figure.last()).to_array().map(f32::to_bits)
    };
    assert_eq!(ends(), ends());
}

#[test]
fn swinging_bones_without_physics_data_are_guessed_and_sag() {
    let mut builder = ModelBuilder::new();
    let root = builder.add_node(node("root", None, Vec3::new(0.0, 1.5, 0.0)));
    let first = builder.add_node(node("strand0", Some(root), Vec3::new(0.1, 0.0, 0.0)));
    let second = builder.add_node(node("strand1", Some(first), Vec3::new(0.1, 0.0, 0.0)));
    let last = builder.add_node(node("strand2", Some(second), Vec3::new(0.1, 0.0, 0.0)));
    let mut model = builder.finish().expect("a strand is a model");
    model.extensions.insert(Swinging(vec![first, second, last]));
    let model = Arc::new(model);

    let rig = rig_of(&model);
    assert_eq!(rig.source(), RigSource::Guess);
    assert_eq!(rig.driven_nodes(), &[first, second, last]);

    let mut run = Run::new(model);
    let rest = run.shown(last);
    run.steps(240);
    let hung = run.shown(last);
    assert!(hung.is_finite());
    assert!(
        hung.y < rest.y - 0.01,
        "the strand sags from {rest} to {hung}"
    );
}

#[test]
fn rates_out_of_range_are_refused() {
    let figure = Figure::hanging(1, |_| {});
    assert!(BoneDynamics::new(rig_of(&figure.model), 1.0).is_err());
}

#[test]
fn strands_stay_rooted_away_from_the_bone_that_holds_them() {
    let roots = [Vec3::new(0.1, 0.2, 0.0), Vec3::new(-0.1, 0.1, 0.05)];
    let figure = Figure::new(&roots, Vec3::NEG_Y, 2, |_, _, _| {});
    let mut run = figure.run();
    for step in 0..60 {
        let turn = Quat::from_rotation_y(step as f32 * 0.05);
        run.instance.set_transform(Mat4::from_quat(turn));
        run.step(&[]);
        for strand in &figure.strands {
            let away = run.shown(strand[0]).distance(run.animated(strand[0]));
            assert!(away < 0.002, "a root is {away} away in step {step}");
        }
    }
}

#[test]
fn a_bent_strand_in_thick_air_neither_drifts_nor_twists() {
    let along = Vec3::new(0.3, -0.8, 0.5).normalize();
    let figure = Figure::new(&[Vec3::new(0.05, 0.1, 0.0)], along, 5, |_, swing, _| {
        swing.feel.air = Profile::from(40.0);
        swing.feel.hertz = Profile::between(1.5, 3.0);
    });
    let mut run = figure.run();
    let turn = |run: &Run, node: NodeId| run.instance.world(node).to_scale_rotation_translation().1;
    let still = turn(&run, figure.last());
    run.move_to(Vec3::new(0.02, 0.0, 0.0));
    run.steps(900);
    let twisted = turn(&run, figure.last()).angle_between(still);
    assert!(twisted < 0.02, "the tip ends up turned by {twisted}");
    assert!(run.largest_lag() < 0.002, "{}", run.largest_lag());
}
