use std::sync::Arc;

use rikka_mmd::{Pmx, PmxBlend, PmxBoneFlags, PmxOffsets};
use rikka_model_core::glam::{Vec3, Vec4};
use rikka_model_core::{Instance, Model, NodeId};
use rikka_rk3d::{Document, Key, License, OwnView, PartRef, RestPose};
use rikka_rk3d_convert::{FromModel, from_model, to_model};
use rikka_vrm::{FirstPersonKind, MeshAnnotation, Vrm};

use crate::support::{
    AVATAR, FOX, KNIGHT, MIKU, assert_same_cloud, document, imported, key, vertices,
};

const SKIRT: &str = "スカート";

fn worn(name: &str) -> Model {
    let document = document(name);
    let outfit: Option<Key> = document.info.default_outfit.clone();
    to_model(&document, outfit.as_ref()).unwrap()
}

#[test]
fn shown_model_looks_like_its_source() {
    for name in [AVATAR, MIKU, KNIGHT, FOX] {
        assert_same_cloud(
            &vertices(&imported(name)),
            &vertices(&worn(name)),
            2e-3,
            name,
        );
    }
}

#[test]
fn an_avatar_keeps_its_face_and_its_gaze() {
    let (source, shown) = (imported(AVATAR), worn(AVATAR));
    let (before, after) = (
        source.extensions.get::<Vrm>().unwrap(),
        shown.extensions.get::<Vrm>().unwrap(),
    );
    let mut meta = after.meta.clone();
    meta.version.clone_from(&before.meta.version);
    meta.references.clone_from(&before.meta.references);
    meta.thumbnail = before.meta.thumbnail;
    assert_eq!(meta, before.meta);
    assert_eq!(before.humanoid.len(), after.humanoid.len());
    assert_eq!(before.expressions.len(), after.expressions.len());
    for expression in &before.expressions {
        let found = after.expression(&expression.name).unwrap();
        assert_eq!(
            expression.morph_binds.is_empty(),
            found.morph_binds.is_empty(),
            "{}",
            expression.name
        );
        assert_eq!(expression.is_binary, found.is_binary);
    }
    assert_eq!(before.look_at, after.look_at);
}

#[test]
fn terms_come_back_when_a_shown_model_is_taken_over() {
    for (name, license) in [
        (AVATAR, License::named("CC BY-NC 4.0")),
        (MIKU, License::named("My own terms")),
    ] {
        let mut document = document(name);
        document.info.authors = vec!["Rin".to_owned()];
        document.info.license = Some(license);
        let shown = to_model(&document, None).unwrap();
        let again = from_model(&shown, &FromModel::new("Again"))
            .unwrap()
            .document;
        assert_eq!(again.info.authors, document.info.authors, "{name}");
        assert_eq!(again.info.license, document.info.license, "{name}");
    }
}

#[test]
fn an_avatar_carries_terms_it_has_no_field_for() {
    let mut document = document(AVATAR);
    document.info.license = Some(License {
        terms: Some("Ask before streaming.".to_owned()),
        third_party: Some("Hair by Len, CC0".to_owned()),
        ..License::named("My own terms")
    });
    let shown = to_model(&document, None).unwrap();
    let meta = &shown.extensions.get::<Vrm>().unwrap().meta;
    assert_eq!(
        meta.third_party_licenses.as_deref(),
        Some("Hair by Len, CC0\nMy own terms\nAsk before streaming.")
    );
}

#[test]
fn parts_tell_who_sees_them() {
    let mut source = imported(AVATAR);
    let nodes: Vec<NodeId> = (0..source.nodes.len() as u32).map(NodeId).collect();
    let meshes = nodes
        .iter()
        .filter(|&&node| source.node(node).mesh.is_some());
    let first_person: Vec<MeshAnnotation> = meshes
        .map(|&node| MeshAnnotation {
            node,
            kind: FirstPersonKind::ThirdPersonOnly,
        })
        .collect();
    source.extensions.get_mut::<Vrm>().unwrap().first_person = first_person;
    let mut document = from_model(&source, &FromModel::new("Rin"))
        .unwrap()
        .document;
    let views = document.parts().map(|(_, part)| part.definition.own_view);
    assert!(views.into_iter().all(|view| view == OwnView::Hidden));

    let face: PartRef = "body/face".parse().unwrap();
    let annotated = |document: &Document| {
        let shown = to_model(document, None).unwrap();
        let vrm = shown.extensions.get::<Vrm>().unwrap().clone();
        (vrm.first_person, shown.meshes.len())
    };
    let (annotations, meshes) = annotated(&document);
    assert_eq!(annotations.len(), meshes);
    let hides = |held: &MeshAnnotation| held.kind == FirstPersonKind::ThirdPersonOnly;
    assert!(annotations.iter().all(hides));

    document.part_mut(&face).unwrap().definition.own_view = OwnView::Only;
    let (annotations, left) = annotated(&document);
    assert_eq!((annotations.len(), left), (meshes - 1, meshes - 1));
}

fn is_idle(offsets: &PmxOffsets) -> bool {
    let PmxOffsets::Material(offsets) = offsets else {
        return false;
    };
    offsets.iter().all(|offset| {
        let still = match offset.blend {
            PmxBlend::Multiply => 1.0,
            PmxBlend::Add => 0.0,
        };
        let tints = [offset.texture_tint, offset.sphere_tint, offset.toon_tint];
        offset.diffuse == Vec4::splat(still)
            && offset.specular == Vec3::splat(still)
            && offset.specular_power == still
            && offset.ambient == Vec3::splat(still)
            && offset.edge_color == Vec4::splat(still)
            && offset.edge_size == still
            && tints.iter().all(|tint| *tint == Vec4::splat(still))
    })
}

#[test]
fn a_figure_of_mmd_keeps_what_its_motions_move() {
    let (source, shown) = (imported(MIKU), worn(MIKU));
    let (before, after) = (
        source.extensions.get::<Pmx>().unwrap(),
        shown.extensions.get::<Pmx>().unwrap(),
    );
    let late = PmxBoneFlags::PHYSICS_AFTER;
    let of_cloth: Vec<&str> = before
        .bones
        .iter()
        .map(|bone| bone.name.as_str())
        .filter(|name| after.bone(name).is_none())
        .collect();
    assert_eq!(before.bones.len(), after.bones.len() + of_cloth.len());
    assert!(
        of_cloth.iter().all(|name| name.contains(SKIRT)),
        "{of_cloth:?}"
    );
    let named = |pmx: &Pmx, index: Option<usize>| index.map(|at| pmx.bones[at].name.clone());
    for (index, one) in before.bones.iter().enumerate() {
        let Some(other) = after.bone(&one.name) else {
            continue;
        };
        let append = one
            .append
            .filter(|append| append.parent < before.bones.len() && append.parent != index);
        for flag in [
            PmxBoneFlags::ROTATABLE,
            PmxBoneFlags::TRANSLATABLE,
            PmxBoneFlags::VISIBLE,
            PmxBoneFlags::OPERABLE,
            PmxBoneFlags::IK,
            late,
        ] {
            assert_eq!(one.flags.has(flag), other.flags.has(flag), "{}", one.name);
        }
        assert_eq!(
            named(before, one.parent),
            named(after, other.parent),
            "{}",
            one.name
        );
        assert_eq!(
            append.map(|append| (named(before, Some(append.parent)), append.ratio)),
            other
                .append
                .map(|append| (named(after, Some(append.parent)), append.ratio)),
            "{}",
            one.name
        );
        assert_eq!(one.layer, other.layer, "{}", one.name);
        let reach = |pmx: &Pmx, bone: &rikka_mmd::PmxBone| {
            let ik = bone.ik.as_ref()?;
            Some((named(pmx, Some(ik.target)), ik.loops, ik.links.len()))
        };
        assert_eq!(reach(before, one), reach(after, other), "{}", one.name);
        assert!(one.position.distance(other.position) < 1e-4, "{}", one.name);
    }
    let ranks = |pmx: &Pmx| -> Vec<String> {
        let mut order: Vec<usize> = (0..pmx.bones.len()).collect();
        order.sort_by_key(|&at| (pmx.bones[at].flags.has(late), pmx.bones[at].layer, at));
        order
            .into_iter()
            .map(|at| pmx.bones[at].name.clone())
            .filter(|name| !of_cloth.contains(&name.as_str()))
            .collect()
    };
    assert_eq!(ranks(before), ranks(after));

    for (one, other) in before.morphs.iter().zip(&after.morphs) {
        assert_eq!((&one.name, one.panel), (&other.name, other.panel));
        if is_idle(&one.offsets) {
            continue;
        }
        assert_eq!(
            std::mem::discriminant(&one.offsets),
            std::mem::discriminant(&other.offsets),
            "{}",
            one.name
        );
    }
    let materials = |pmx: &Pmx| -> Vec<String> {
        let mut names: Vec<String> = pmx.materials.iter().map(|held| held.name.clone()).collect();
        names.dedup();
        names
    };
    assert_eq!(
        materials(before),
        materials(after),
        "materials are drawn in the same order, whatever parts they are on"
    );
    let groups = |pmx: &Pmx| -> Vec<(String, usize)> {
        pmx.display_frames
            .iter()
            .filter(|frame| !frame.special && !frame.targets.is_empty())
            .map(|frame| (frame.name.clone(), frame.targets.len()))
            .collect()
    };
    let (mut before, mut after) = (groups(before), groups(after));
    let skirt = |held: &mut Vec<(String, usize)>| {
        let at = held.iter().position(|(name, _)| name == "スカート");
        at.map_or(0, |at| held.remove(at).1)
    };
    assert!(
        skirt(&mut after) < skirt(&mut before),
        "cloth needs no bones"
    );
    assert_eq!(before, after);
}

#[test]
fn shapes_of_the_body_move_its_bones() {
    let mut document = document(AVATAR);
    let head = document
        .body
        .skeleton
        .bones
        .iter()
        .find(|bone| bone.human == Some(rikka_model_core::HumanBone::Head))
        .map(|bone| rikka_rk3d::ElementRef::body(bone.key.clone()))
        .unwrap();
    document.body.definition.shapes.insert(
        key("tall"),
        rikka_rk3d::BodyShape {
            name: "Tall".to_owned(),
            default: 1.0,
            min: 0.0,
            max: 1.0,
            morphs: Vec::new(),
            bones: vec![rikka_rk3d::ShapeBone {
                bone: head,
                translation: Vec3::Y * 0.1,
                rotation: rikka_model_core::glam::Quat::IDENTITY,
                scale: Vec3::ONE,
            }],
        },
    );
    let height = |model: Model| {
        let model = Arc::new(model);
        let instance = Instance::new(Arc::clone(&model));
        let head = model.extensions.get::<Vrm>().unwrap().humanoid.clone();
        let node: NodeId = head.bone(rikka_model_core::HumanBone::Head).unwrap();
        instance.world(node).w_axis.y
    };
    let grown = height(to_model(&document, None).unwrap());
    document.body.definition.shapes.clear();
    let before = height(to_model(&document, None).unwrap());
    assert!((grown - before - 0.1).abs() < 1e-3, "{grown} {before}");
    assert_eq!(document.body.skeleton.rest_pose, RestPose::T);
}
