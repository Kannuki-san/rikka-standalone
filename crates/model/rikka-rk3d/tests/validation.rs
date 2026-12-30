use rikka_model_core::glam::{Quat, Vec3, Vec4};
use rikka_rk3d::{
    AnimationChannel, AnimationTarget, Approval, ApprovalState, ColorStop, Document, Garment, Key,
    KeyMaker, Modifier, ModifierOperation, NaturalShape, Paint, PaintNode, Problem, Profile, Rule,
    SurfaceMeasure, Swing, Weights,
};

use crate::support::{element, key, part, sample};

fn found(edit: impl FnOnce(&mut Document)) -> Vec<Problem> {
    let mut document = sample();
    edit(&mut document);
    let report = document.validate();
    assert_eq!(document.to_bytes().is_err(), !report.is_empty());
    report.iter().map(|(problem, _)| problem).collect()
}

fn torso(document: &mut Document) -> &mut rikka_rk3d::Part {
    document.part_mut(&part("body/torso")).unwrap()
}

fn shirt(document: &mut Document) -> &mut rikka_rk3d::Part {
    document.part_mut(&part("uniform/shirt")).unwrap()
}

fn garment(document: &mut Document) -> &mut Garment {
    shirt(document).definition.garment.as_mut().unwrap()
}

fn swing(document: &mut Document) -> &mut Swing {
    let skirt = document.part_mut(&part("uniform/skirt")).unwrap();
    &mut skirt.definition.swings[0]
}

fn modifiers(document: &mut Document) -> &mut Vec<Modifier> {
    let skirt = document.part_mut(&part("uniform/skirt")).unwrap();
    &mut skirt.construction.as_mut().unwrap().modifiers
}

fn channels(document: &mut Document) -> &mut Vec<AnimationChannel> {
    &mut document.animations.get_mut(&key("nod")).unwrap().channels
}

#[test]
fn sample_is_sound() {
    let report = sample().validate();
    assert!(report.is_empty(), "{report}: {report:#?}");
}

#[test]
fn contradictions_are_found() {
    type Edit = fn(&mut Document);
    let cases: &[(&str, Problem, Edit)] = &[
        ("missing part", Problem::BrokenReference, |document| {
            document.body.definition.wear.insert(part("body/gone"));
        }),
        ("bone twice in a swing", Problem::InvalidValue, |document| {
            let strand = swing(document).strands[0].clone();
            swing(document).strands.push(strand);
        }),
        (
            "strand from tip to root",
            Problem::InvalidValue,
            |document| {
                swing(document).strands[0].reverse();
            },
        ),
        ("feel out of range", Problem::InvalidValue, |document| {
            swing(document).feel.support = Profile::from(1.5);
        }),
        ("missing path", Problem::BrokenReference, |document| {
            shirt(document).mesh.paths.remove(&key("over"));
        }),
        ("path passing twice", Problem::BrokenMesh, |document| {
            let path = shirt(document).mesh.paths.get_mut(&key("over")).unwrap();
            path.points = vec![1, 4, 1].into();
        }),
        (
            "zipper without opening",
            Problem::InvalidValue,
            |document| {
                garment(document).openings.clear();
            },
        ),
        ("weightless fabric", Problem::InvalidValue, |document| {
            garment(document).fabric.weight = 0.0;
        }),
        ("pattern without map", Problem::InvalidValue, |document| {
            garment(document).natural = NaturalShape::Pattern {
                uv_map: key("gone"),
                size: 1.0,
            };
        }),
        ("fastener twice", Problem::DuplicateKey, |document| {
            let button = garment(document).fasteners[0].clone();
            garment(document).fasteners.push(button);
        }),
        ("channel twice", Problem::DuplicateKey, |document| {
            channels(document)[1].key = key("head-rotation");
        }),
        (
            "two channels for one bone",
            Problem::InvalidValue,
            |document| {
                let mut other = channels(document)[0].clone();
                other.key = key("other");
                other.target = AnimationTarget::Rotation {
                    bone: element("#head"),
                };
                channels(document).push(other);
            },
        ),
        ("frame without values", Problem::InvalidValue, |document| {
            channels(document)[0].frames.times.edit().push(2.0);
        }),
        ("missing region", Problem::BrokenReference, |document| {
            torso(document).mesh.regions.remove(&key("chest"));
        }),
        ("bone out of reach", Problem::BrokenReference, |document| {
            let shirt = document.part_mut(&part("uniform/shirt")).unwrap();
            shirt.definition.attach = None;
            shirt.mesh.weights.as_mut().unwrap().joints[0] = element("uniform/skirt#front-1");
        }),
        ("two bones", Problem::DuplicateKey, |document| {
            document.body.skeleton.bones[1].key = key("hips");
            document.body.skeleton.bones[1].parent = None;
        }),
        ("bone loop", Problem::Cycle, |document| {
            document.body.skeleton.bones[0].parent = Some(element("#twist"));
        }),
        ("outfit loop", Problem::Cycle, |document| {
            let uniform = document.outfits.get_mut(&key("uniform")).unwrap();
            uniform.definition.extends = Some(key("summer"));
        }),
        ("expression loop", Problem::Cycle, |document| {
            let bind = document.body.expressions[1].expressions[0].clone();
            document.body.expressions[0]
                .expressions
                .push(rikka_rk3d::ExpressionBind {
                    expression: key("grin"),
                    ..bind
                });
        }),
        ("constraint loop", Problem::Cycle, |document| {
            document.body.skeleton.constraints[0].rule = Rule::Roll {
                source: element("#twist"),
                axis: Vec3::X,
            };
        }),
        ("short array", Problem::BrokenMesh, |document| {
            torso(document).mesh.positions.edit().pop();
        }),
        ("not a number", Problem::BrokenMesh, |document| {
            torso(document).mesh.positions.edit()[0].x = f32::NAN;
        }),
        ("repeated id", Problem::BrokenMesh, |document| {
            torso(document).mesh.points.edit()[1] = 1;
        }),
        ("used id", Problem::BrokenMesh, |document| {
            torso(document).mesh.next_point_id = 2;
        }),
        ("missing slot", Problem::BrokenMesh, |document| {
            torso(document).mesh.face_materials.edit()[0] = 9;
        }),
        ("unwanted zero", Problem::BrokenMesh, |document| {
            let mesh = &mut torso(document).mesh;
            let weights: &mut Weights = mesh.weights.as_mut().unwrap();
            weights.values.edit()[0] = 0.0;
        }),
        ("plain order", Problem::BrokenMesh, |document| {
            let mesh = &mut torso(document).mesh;
            mesh.draw_order = mesh.faces.clone();
        }),
        ("wide value", Problem::InvalidValue, |document| {
            document.body.expressions[0].materials[0].value.pop();
        }),
        (
            "missing bone in a group",
            Problem::BrokenReference,
            |document| {
                document.body.skeleton.groups[0].bones[0] = element("#gone");
            },
        ),
        ("missing operand", Problem::BrokenReference, |document| {
            modifiers(document)[5].operation = ModifierOperation::Wrap {
                part: part("body/gone"),
                offset: 0.0,
                outside_only: false,
            };
        }),
        ("made from itself", Problem::Cycle, |document| {
            modifiers(document)[5].operation = ModifierOperation::Wrap {
                part: part("uniform/skirt"),
                offset: 0.0,
                outside_only: false,
            };
        }),
        ("two modifiers", Problem::DuplicateKey, |document| {
            modifiers(document)[1].key = key("step-0");
        }),
        ("endless levels", Problem::InvalidValue, |document| {
            modifiers(document)[1].operation = ModifierOperation::Subdivide {
                levels: 200,
                smooth: true,
            };
        }),
        ("endless lattice", Problem::InvalidValue, |document| {
            modifiers(document)[1].operation = ModifierOperation::Lattice {
                center: Vec3::ZERO,
                turn: Quat::IDENTITY,
                size: Vec3::ONE,
                resolution: [u32::MAX; 3],
                points: Vec::new(),
            };
        }),
        ("broken cage", Problem::BrokenMesh, |document| {
            let skirt = document.part_mut(&part("uniform/skirt")).unwrap();
            let cage = &mut skirt.construction.as_mut().unwrap().cage;
            cage.positions.edit().pop();
        }),
    ];
    for (name, problem, edit) in cases {
        let found = found(edit);
        assert!(found.contains(problem), "{name}: {found:?}");
    }
}

#[test]
fn bad_shapes_can_be_saved() {
    let mut document = sample();
    let mesh = &mut torso(&mut document).mesh;
    let first = mesh.positions[0];
    for position in mesh.positions.edit().iter_mut().take(4) {
        *position = first;
    }
    let weights = mesh.weights.as_mut().unwrap();
    for weight in weights.values.edit().iter_mut() {
        *weight *= 3.0;
    }
    assert!(document.to_bytes().is_ok());
}

#[test]
fn reports_count_beyond_what_they_list() {
    let mut document = sample();
    let bones = (0..250)
        .map(|at| rikka_rk3d::Bone::new(key(&format!("lost-{at}")), "", Some(element("#nowhere"))));
    document.body.skeleton.bones.extend(bones);
    let report = document.validate();
    let problems = report.of(Problem::BrokenReference).unwrap();
    assert_eq!((problems.places.len(), problems.total), (100, 250));
}

#[test]
fn keys_are_checked_and_made_from_names() {
    for refused in ["", "A", "-a", "a_b", "名", "con", "com1", &"a".repeat(65)] {
        assert!(Key::new(refused).is_err(), "{refused}");
    }
    let mut maker = KeyMaker::new();
    let made: Vec<String> = [
        "leftUpperArm",
        "左腕",
        "左腕",
        "J_Bip_C_Hips",
        "NUL",
        "a b",
        "A-B",
    ]
    .iter()
    .map(|name| maker.make(name, "bone 12").to_string())
    .collect();
    assert_eq!(
        made,
        [
            "left-upper-arm",
            "bone-12",
            "bone-12-2",
            "j-bip-c-hips",
            "nul-2",
            "a-b",
            "a-b-2"
        ]
    );
    let long = maker.make(&"x".repeat(80), "");
    let longer = maker.make(&"x".repeat(80), "");
    assert_ne!(long, longer);
}

#[test]
fn many_elements_of_one_name_get_their_keys_promptly() {
    const COUNT: usize = 100_000;
    let mut maker = KeyMaker::new();
    let last = (0..COUNT).map(|_| maker.make("Cube", "")).last();
    assert_eq!(last, Some(key(&format!("cube-{COUNT}"))));
    let long = "x".repeat(80);
    let made: std::collections::BTreeSet<Key> = (0..COUNT)
        .map(|at| maker.make(&format!("{long}{at}"), ""))
        .collect();
    assert_eq!(made.len(), COUNT);
}

#[test]
fn approvals_expire_with_what_they_were_about() {
    let mut document = sample();
    let approval = document.approvals[0].clone();
    assert_eq!(document.approval_state(&approval), ApprovalState::Outdated);
    let approval = Approval {
        basis: document
            .geometry_digest(&approval.subjects, approval.outfit.as_ref(), None)
            .unwrap(),
        ..approval
    };
    assert_eq!(document.approval_state(&approval), ApprovalState::Current);
    document
        .part_mut(&part("uniform/skirt"))
        .unwrap()
        .mesh
        .positions
        .edit()[0] += Vec3::X;
    assert_eq!(document.approval_state(&approval), ApprovalState::Current);
    torso(&mut document).mesh.positions.edit()[0] += Vec3::X;
    assert_eq!(document.approval_state(&approval), ApprovalState::Outdated);
    let shirt = document.part_mut(&part("uniform/shirt")).unwrap();
    shirt.definition.overlaps.clear();
    shirt.definition.garment = None;
    shirt.mesh.regions.clear();
    assert_eq!(document.approval_state(&approval), ApprovalState::Orphaned);
    assert!(document.to_bytes().is_ok());
}

#[test]
fn a_painting_that_reads_itself_or_nothing_is_refused() {
    let nodes = |document: &mut Document, change: &dyn Fn(&mut Paint)| {
        let outfit = document.outfits.get_mut(&key("uniform")).unwrap();
        let cotton = outfit.materials.materials.get_mut(&key("cotton")).unwrap();
        change(cotton.paint.as_mut().unwrap());
    };
    let looped = PaintNode::Adjust {
        input: key("all"),
        hue: 0.0,
        saturation: 1.0,
        brightness: 1.0,
        contrast: 1.0,
        invert: false,
    };
    let mut document = sample();
    nodes(&mut document, &|paint| {
        paint.nodes.insert(key("shifted"), looped.clone());
    });
    assert!(document.validate().to_string().contains("reads itself"));
    let mut document = sample();
    nodes(&mut document, &|paint| {
        paint.nodes.remove(&key("grain"));
    });
    assert!(document.validate().to_string().contains("no such node"));
    let mut document = sample();
    nodes(&mut document, &|paint| {
        let nowhere = PaintNode::Surface {
            by: SurfaceMeasure::Facing {
                direction: Vec3::ZERO,
            },
            stops: vec![ColorStop {
                at: 0.0,
                color: Vec4::ONE,
            }],
        };
        paint.nodes.insert(key("grain"), nowhere);
    });
    assert!(document.validate().to_string().contains("no length"));
}
