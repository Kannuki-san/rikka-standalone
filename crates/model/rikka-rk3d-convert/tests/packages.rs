use rikka_model_core::glam::Vec3;
use rikka_model_core::{HumanBone, NodeId, Transform};
use rikka_rk3d::{ColliderShape, Rule, SwingRange, Viseme};
use rikka_rk3d_convert::{FromModel, from_model};
use rikka_unity::{
    ConstraintKind, UnityAvatar, UnityComponent, UnityComponentKind, UnityFields, UnityValue,
};
use rikka_vrm::Vrm;

use crate::support::{AVATAR, imported};

fn fields<const N: usize>(held: [(&str, UnityValue); N]) -> UnityFields {
    held.into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

fn text(value: impl ToString) -> UnityValue {
    UnityValue::Text(value.to_string())
}

fn vector(value: Vec3) -> UnityValue {
    UnityValue::Fields(fields([
        ("x", text(value.x)),
        ("y", text(value.y)),
        ("z", text(value.z)),
    ]))
}

fn component(kind: UnityComponentKind, node: NodeId, fields: UnityFields) -> UnityComponent {
    UnityComponent {
        kind,
        node: Some(node),
        offset: Transform::IDENTITY,
        fields,
    }
}

#[test]
fn what_moves_an_avatar_of_unity_comes_along() {
    let mut model = imported(AVATAR);
    let vrm = model.extensions.remove::<Vrm>().unwrap();
    let human = |bone: HumanBone| vrm.humanoid.bone(bone).unwrap();
    let (head, arm, hand) = (
        human(HumanBone::Head),
        human(HumanBone::LeftLowerArm),
        human(HumanBone::LeftHand),
    );
    let is_on_head = |node: NodeId| {
        let above = |node: &NodeId| model.node(*node).parent;
        std::iter::successors(Some(node), above).any(|above| above == head)
    };
    let mut strands = vrm.spring_bone.springs.iter().map(|spring| &spring.joints);
    let strand = strands
        .find(|joints| joints.len() > 1 && is_on_head(joints[0].node))
        .expect("hair that swings");
    let root = strand[0].node;
    let morph = model
        .nodes
        .iter()
        .enumerate()
        .find_map(|(index, node)| {
            let target = model.mesh(node.mesh?).morph_targets.first()?;
            Some((NodeId(index as u32), target.name.clone()))
        })
        .unwrap();
    let mut mouths = vec![text(""); 10];
    mouths.push(text(&morph.1));
    let components = vec![
        component(
            UnityComponentKind::PhysBoneCollider,
            head,
            fields([
                ("shapeType", text(1)),
                ("radius", text(0.08)),
                ("height", text(0.3)),
                ("insideBounds", text(0)),
                ("position", vector(Vec3::new(0.1, 0.05, 0.0))),
            ]),
        ),
        component(
            UnityComponentKind::PhysBone,
            root,
            fields([
                ("version", text(1)),
                ("pull", text(0.4)),
                ("spring", text(0.5)),
                ("gravity", text(0.2)),
                ("radius", text(0.03)),
                ("limitType", text(1)),
                ("maxAngleX", text(60)),
                (
                    "colliders",
                    UnityValue::List(vec![UnityValue::Component(0)]),
                ),
            ]),
        ),
        component(
            UnityComponentKind::VrcConstraint(ConstraintKind::Rotation),
            arm,
            fields([
                ("GlobalWeight", text(0.5)),
                ("AffectsRotationY", text(0)),
                (
                    "Sources",
                    UnityValue::List(vec![UnityValue::Fields(fields([
                        (
                            "SourceTransform",
                            UnityValue::Node(hand, Transform::IDENTITY),
                        ),
                        ("Weight", text(0.75)),
                    ]))]),
                ),
            ]),
        ),
        component(
            UnityComponentKind::AvatarDescriptor,
            head,
            fields([
                ("lipSync", text(3)),
                (
                    "VisemeSkinnedMesh",
                    UnityValue::Node(morph.0, Transform::IDENTITY),
                ),
                ("VisemeBlendShapes", UnityValue::List(mouths)),
            ]),
        ),
    ];
    model.extensions.insert(UnityAvatar {
        humanoid: vrm.humanoid.clone(),
        components,
        ..UnityAvatar::default()
    });

    let document = from_model(&model, &FromModel::new("avatar"))
        .unwrap()
        .document;
    let (_, holder) = document
        .parts()
        .find(|(_, part)| !part.definition.swings.is_empty())
        .unwrap();
    let swing = &holder.definition.swings[0];
    assert!((swing.radius.value - 0.03).abs() < 1e-5);
    let Some(SwingRange::Cone { angle }) = swing.limit.as_ref().map(|limit| &limit.range) else {
        panic!("{:?}", swing.limit);
    };
    assert!((angle.value - 60f32.to_radians()).abs() < 1e-4);
    assert_eq!(swing.colliders.len(), 1);
    let collider = &document.body.skeleton.colliders[0];
    let ColliderShape::Capsule { start, end, radius } = collider.shape else {
        panic!("{collider:?}");
    };
    assert!((radius - 0.08).abs() < 1e-5);
    assert!((start.distance(end) - 0.14).abs() < 1e-4);
    assert!(start.x < 0.0, "unity counts x the other way: {start}");

    let constraint = &document.body.skeleton.constraints[0];
    assert_eq!(constraint.weight, 0.5);
    let Rule::Rotation { sources, axes, .. } = &constraint.rule else {
        panic!("{:?}", constraint.rule);
    };
    assert_eq!(sources[0].weight, 0.75);
    assert_eq!((axes.x, axes.y, axes.z), (true, false, true));

    let mouth = document
        .body
        .expressions
        .iter()
        .find(|held| {
            held.roles
                .contains(&rikka_rk3d::Role::Viseme { sound: Viseme::Aa })
        })
        .unwrap();
    assert!(!mouth.morphs.is_empty());
}
