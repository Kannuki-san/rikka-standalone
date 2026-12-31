use rikka_mmd::{Pmx, PmxGroupOffset, PmxMorph, PmxOffsets, PmxPanel};
use rikka_model_core::glam::{Mat4, Vec3};
use rikka_model_core::{
    HumanBone, MorphTarget, Node, NodeId, Outline, OutlineWidth, Shading, Toon, Unlit,
};
use rikka_rk3d::{
    Document, FacePanel, ModelKind, Owner, PartRef, PoseRole, RestPose, Role, Rule, Viseme,
};
use rikka_rk3d_convert::{FromModel, from_model, to_model};

use crate::support::{AVATAR, FOX, KNIGHT, MIKU, converted, document, imported, key};

#[test]
fn converted_models_can_be_saved_and_read_back() {
    for name in [AVATAR, MIKU, KNIGHT, FOX] {
        let document = document(name);
        let bytes = document.to_bytes().unwrap();
        let read = Document::from_bytes(&bytes).unwrap();
        assert_eq!(read.document, document, "{name}");
    }
}

#[test]
fn triangles_without_an_area_are_left_out() {
    let faces = |document: &Document| -> usize {
        let parts = document.body.parts.values();
        let worn = document
            .outfits
            .values()
            .flat_map(|held| held.parts.values());
        parts.chain(worn).map(|part| part.mesh.face_count()).sum()
    };
    let mut source = imported(FOX);
    let whole = from_model(&source, &FromModel::new("Fox")).unwrap();
    let mesh = &mut source.meshes[0];
    mesh.indices[4] = mesh.indices[3];
    let held = from_model(&source, &FromModel::new("Fox")).unwrap();
    assert_eq!(faces(&held.document), faces(&whole.document) - 1);
    Document::from_bytes(&held.document.to_bytes().unwrap()).unwrap();
}

#[test]
fn unlit_surfaces_and_see_through_outlines_survive_the_file() {
    let shadings = [
        Shading::Unlit(Unlit {
            transparent_depth_write: true,
            render_order: 3,
            ..Unlit::default()
        }),
        Shading::Toon(Toon {
            outline: Outline {
                width: OutlineWidth::World(0.001),
                opacity: 0.4,
                ..Outline::default()
            },
            ..Toon::default()
        }),
    ];
    for shading in shadings {
        let mut source = imported(FOX);
        for material in &mut source.materials {
            material.shading = shading;
        }
        let held = from_model(&source, &FromModel::new("Fox"))
            .unwrap()
            .document;
        let read = Document::from_bytes(&held.to_bytes().unwrap()).unwrap();
        let shown = to_model(&read.document, None).unwrap();
        assert!(!shown.materials.is_empty());
        for material in &shown.materials {
            assert_eq!(material.shading, shading);
        }
    }
}

#[test]
fn same_file_gives_same_document() {
    let (one, other) = (document(MIKU), document(MIKU));
    assert_eq!(one.fingerprint().unwrap(), other.fingerprint().unwrap());
}

#[test]
fn avatar_keeps_what_vrm_says() {
    let document = document(AVATAR);
    assert_eq!(document.info.kind, ModelKind::Character);
    assert_eq!(document.body.skeleton.rest_pose, RestPose::T);
    let human = |bone: HumanBone| {
        document
            .body
            .skeleton
            .bones
            .iter()
            .find(|held| held.human == Some(bone))
            .map(|held| held.key.to_string())
    };
    assert_eq!(human(HumanBone::Hips).as_deref(), Some("hips"));
    assert_eq!(
        human(HumanBone::LeftUpperArm).as_deref(),
        Some("left-upper-arm")
    );
    let mouth = document
        .body
        .expressions
        .iter()
        .find(|held| held.roles.contains(&Role::Viseme { sound: Viseme::Aa }))
        .unwrap();
    assert!(!mouth.morphs.is_empty());
    let swings: usize = document
        .parts()
        .map(|(_, part)| part.definition.swings.len())
        .sum();
    assert!(swings > 0);
    assert!(document.info.license.is_some());
    assert!(document.body.definition.gaze.is_some());
    assert!(
        document
            .poses
            .values()
            .any(|pose| pose.role == Some(PoseRole::APose))
    );
}

#[test]
fn clothes_part_from_the_body_and_hang_without_bones() {
    let document = document(MIKU);
    let outfit = &document.outfits[&key("default")];
    assert!(!outfit.parts.is_empty());
    let mut hanging = outfit
        .parts
        .values()
        .filter(|part| part.definition.garment.is_some())
        .peekable();
    assert!(hanging.peek().is_some());
    assert!(hanging.all(|part| part.definition.bones.is_empty()));
    let resolved = document.resolve(Some(&key("default"))).unwrap();
    assert_eq!(resolved.parts.len(), document.parts().count());
    assert!(resolved.is_complete());
    let bare = document.resolve(None).unwrap();
    assert!(bare.parts.keys().all(|place| place.owner == Owner::Body));
}

#[test]
fn a_figure_of_mmd_keeps_its_rig() {
    let document = document(MIKU);
    let skeleton = &document.body.skeleton;
    assert!(!skeleton.groups.is_empty());
    assert!(skeleton.bones.iter().any(|bone| bone.tail.is_some()));
    let moves = |bone: &rikka_rk3d::Bone| bone.handle.as_ref().is_some_and(|held| held.moves);
    assert!(skeleton.bones.iter().any(moves));
    let constraints: Vec<&Rule> = document
        .body
        .skeleton
        .constraints
        .iter()
        .map(|constraint| &constraint.rule)
        .collect();
    assert!(
        constraints
            .iter()
            .any(|rule| matches!(rule, Rule::Ik { .. }))
    );
    assert_eq!(document.body.skeleton.rest_pose, RestPose::A);
}

#[test]
fn morph_groups_that_add_themselves_are_kept_without_the_loop() {
    let mut source = imported(MIKU);
    let morphs = &mut source.extensions.get_mut::<Pmx>().unwrap().morphs;
    let first = morphs.len();
    let plain = morphs
        .iter()
        .position(|morph| morph.offsets == PmxOffsets::Vertex)
        .unwrap();
    let group = |name: &str, added: &[usize]| PmxMorph {
        name: name.to_owned(),
        english_name: String::new(),
        panel: PmxPanel::Other,
        offsets: PmxOffsets::Group(
            added
                .iter()
                .map(|&morph| PmxGroupOffset { morph, ratio: 0.5 })
                .collect(),
        ),
    };
    morphs.extend([
        group("itself", &[first, plain]),
        group("below", &[plain]),
        group("one", &[first + 1, first + 3]),
        group("other", &[first + 2, plain]),
    ]);
    let held = from_model(&source, &FromModel::new("Miku")).unwrap();
    let expressions = &held.document.body.expressions;
    let added = |name: &str| -> Vec<&str> {
        let found = expressions.iter().find(|held| held.name == name).unwrap();
        let binds = found.expressions.iter();
        binds.map(|bind| bind.expression.as_str()).collect()
    };
    let plain = expressions[plain].key.as_str();
    assert_eq!(added("itself"), [plain]);
    assert_eq!(added("one"), ["below", "other"]);
    assert_eq!(added("other"), [plain]);
}

#[test]
fn long_chains_of_bones_with_one_name_are_read_promptly() {
    const COUNT: usize = 30_000;
    let mut source = imported(FOX);
    let mut above = source.skins[0].joints[0];
    for _ in 0..COUNT {
        let next = NodeId(source.nodes.len() as u32);
        source.nodes[above.index()].children.push(next);
        source.nodes.push(Node {
            parent: Some(above),
            ..Node::new("Bone")
        });
        above = next;
    }
    source.skins[0].joints.push(above);
    source.skins[0].inverse_bind.push(Mat4::IDENTITY);
    let held = from_model(&source, &FromModel::new("Fox")).unwrap();
    assert!(held.document.body.skeleton.bones.len() > COUNT);
}

#[test]
fn many_small_morphs_are_read_promptly_and_exactly() {
    const COUNT: usize = 100_000;
    let mut source = imported(FOX);
    let mesh = &mut source.meshes[0];
    let moved = mesh.indices[0];
    let delta = Vec3::new(0.1, 0.0, 1e-6);
    mesh.morph_targets = (0..COUNT)
        .map(|_| {
            let mut target = MorphTarget::new("Twitch");
            target.push(moved, delta, None);
            target
        })
        .collect();
    let held = from_model(&source, &FromModel::new("Fox")).unwrap();
    let (_, part) = held.document.parts().next().unwrap();
    let morphs = &part.mesh.morphs;
    assert_eq!(morphs.len(), COUNT);
    for morph in [&morphs[0], &morphs[COUNT - 1]] {
        let [kept] = morph.shape.positions[..] else {
            panic!("{:?}", morph.shape.positions);
        };
        assert!(kept.abs_diff_eq(delta, 1e-9), "{kept} is not {delta}");
    }
}

#[test]
fn props_stay_whole() {
    let converted = converted(FOX);
    let document = converted.document;
    assert!(document.outfits.is_empty());
    assert!(!document.animations.is_empty());
    let (place, part) = document.parts().next().unwrap();
    assert_eq!(place, PartRef::new(Owner::Body, place.part.clone()));
    assert!(part.mesh.weights.is_some());
}

#[test]
fn morphs_of_a_face_become_expressions() {
    let mut model = imported(MIKU);
    model.extensions.remove::<Pmx>().unwrap();
    let mesh = &mut model.meshes[0];
    let positions = &mesh.vertices.positions;
    let lowest = (0..positions.len())
        .min_by(|&one, &other| positions[one].y.total_cmp(&positions[other].y))
        .unwrap();
    let mut feet = MorphTarget::new("Bigger feet");
    feet.push(lowest as u32, Vec3::Z * 0.1, None);
    mesh.morph_targets.push(feet);
    let mut targets = mesh.morph_targets.iter_mut();
    targets.find(|held| held.name == "笑い").unwrap().name = "あ".to_owned();

    let document = from_model(&model, &FromModel::new("Miku"))
        .unwrap()
        .document;
    let expressions = &document.body.expressions;
    let find = |name: &str| expressions.iter().find(|held| held.name == name);
    let blink = find("まばたき").unwrap();
    assert_eq!(blink.key, key("blink"));
    assert!(!blink.morphs.is_empty());
    let preset = |name: &str| Role::Vrm {
        preset: name.to_owned(),
    };
    let listed = |panel: FacePanel| Role::Panel { panel };
    assert_eq!(blink.roles, [preset("blink"), listed(FacePanel::Eye)]);
    let mouth = find("あ").unwrap();
    let sound = Role::Viseme { sound: Viseme::Aa };
    assert_eq!(mouth.roles, [preset("aa"), sound, listed(FacePanel::Mouth)]);
    assert!(find("Bigger feet").is_none());
}
