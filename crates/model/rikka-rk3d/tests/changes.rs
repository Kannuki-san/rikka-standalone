use rikka_model_core::glam::{Vec2, Vec3, Vec4};
use rikka_polymesh::Domain;
use rikka_rk3d::{
    Attribute, AttributeValues, ColorDeltas, CornerDeltas, Document, EdgeFlags, ElementKind,
    Frames, InBetween, Key, MeshPlace, ModifierOperation, PartMaterial, PatchError, Skinning, Step,
    Weights, compare, compare_branches,
};
use rikka_test_property::{Source, check};
use serde_json::json;

use crate::support::{element, key, part, sample};

fn torso(document: &mut Document) -> &mut rikka_rk3d::Part {
    document.part_mut(&part("body/torso")).unwrap()
}

#[test]
fn equal_documents_do_not_differ() {
    assert!(compare(&sample(), &sample()).unwrap().is_empty());
}

#[test]
fn repainted_weight_is_the_only_change() {
    let before = sample();
    let mut after = before.clone();
    let weights = torso(&mut after).mesh.weights.as_mut().unwrap();
    weights.values.edit()[0] = 0.5;
    let changes = compare(&before, &after).unwrap();
    assert!(changes.documents.is_empty(), "{:?}", changes.documents);
    let [mesh] = &changes.meshes[..] else {
        panic!("{:?}", changes.meshes);
    };
    let [column] = &mesh.columns[..] else {
        panic!("{:?}", mesh.columns);
    };
    assert_eq!((column.column.as_str(), column.rows.len()), ("weights", 1));
    assert_eq!(column.rows[0].key, [1, 0, 0]);
}

#[test]
fn a_cage_and_its_modifiers_change_on_their_own() {
    let before = sample();
    let mut after = before.clone();
    let skirt = after.part_mut(&part("uniform/skirt")).unwrap();
    let construction = skirt.construction.as_mut().unwrap();
    construction.modifiers[1].operation = ModifierOperation::Subdivide {
        levels: 3,
        smooth: true,
    };
    let changes = compare(&before, &after).unwrap();
    assert!(changes.meshes.is_empty(), "{:?}", changes.meshes);
    let path: String = changes.documents[0].changes[0]
        .path
        .iter()
        .map(Step::to_string)
        .collect();
    assert_eq!(path, ".construction.modifiers[step-1].operation.levels");
    assert_eq!(before.apply(&changes).unwrap(), after);

    let skirt = after.part_mut(&part("uniform/skirt")).unwrap();
    let construction = skirt.construction.as_mut().unwrap();
    construction.cage.positions.edit()[0] += Vec3::Y;
    let changes = compare(&before, &after).unwrap();
    assert_eq!(changes.meshes.len(), 1);
    assert_eq!(changes.meshes[0].mesh, MeshPlace::Cage);
    assert_eq!(before.apply(&changes).unwrap(), after);
    assert_eq!(after.apply(&changes.inverted()).unwrap(), before);
}

#[test]
fn a_cage_is_taken_back_after_its_part_got_another_slot() {
    let skirt = part("uniform/skirt");
    let added = sample();
    let mut before = added.clone();
    before.part_mut(&skirt).unwrap().construction = None;
    let with_belt = |document: &Document| {
        let mut document = document.clone();
        let slots = &mut document.part_mut(&skirt).unwrap().definition.materials;
        slots.push(PartMaterial {
            key: key("belt"),
            ..slots[0].clone()
        });
        document
    };
    let back = compare(&before, &added).unwrap().inverted();
    assert_eq!(with_belt(&added).apply(&back).unwrap(), with_belt(&before));
}

fn frames(document: &mut Document, channel: usize) -> &mut Frames {
    let nod = document.animations.get_mut(&key("nod")).unwrap();
    &mut nod.channels[channel].frames
}

#[test]
fn frames_change_by_channel() {
    let before = sample();
    let mut ours = before.clone();
    *frames(&mut ours, 1) = Frames::new(vec![0.5, 0.75], vec![0.0, 1.0, 0.0, 0.0, 0.5, 0.0]);
    let changes = compare(&before, &ours).unwrap();
    assert!(changes.documents.is_empty(), "{:?}", changes.documents);
    assert_eq!(changes.frames.len(), 1);
    assert_eq!(before.apply(&changes).unwrap(), ours);
    assert_eq!(ours.apply(&changes.inverted()).unwrap(), before);

    let mut theirs = before.clone();
    frames(&mut theirs, 0).times.edit()[1] = 3.0;
    let branches = compare_branches(&before, &ours, &theirs).unwrap();
    assert!(branches.conflicts.is_empty());
    let mut joined = ours.clone();
    *frames(&mut joined, 0) = frames(&mut theirs, 0).clone();
    assert_eq!(ours.apply(&branches.theirs).unwrap(), joined);

    frames(&mut theirs, 1).values.edit()[1] = 0.25;
    let branches = compare_branches(&before, &ours, &theirs).unwrap();
    assert_eq!(branches.conflicts.len(), 1);
    let refused = ours.apply(&branches.theirs);
    assert!(matches!(refused, Err(PatchError::Conflict { .. })));
}

fn shown_slots(document: &Document) -> Vec<Key> {
    let torso = document.part(&part("body/torso")).unwrap();
    let slots = &torso.definition.materials;
    let shown = torso.mesh.face_materials.iter();
    shown
        .map(|&slot| slots[usize::from(slot)].key.clone())
        .collect()
}

fn show(document: &mut Document, slots: &[&str], shown: &[u16]) {
    let torso = torso(document);
    let known = torso.definition.materials[0].clone();
    let slot = |name: &&str| PartMaterial {
        key: key(name),
        ..known.clone()
    };
    torso.definition.materials = slots.iter().map(slot).collect();
    let faces = torso.mesh.face_count();
    let shown = shown.iter().copied().cycle().take(faces);
    torso.mesh.face_materials = shown.collect();
}

#[test]
fn faces_keep_their_slots_when_slots_come_go_and_move() {
    let version = |slots: &[&str], shown: &[u16]| {
        let mut document = sample();
        show(&mut document, slots, shown);
        document
    };
    let versions = [
        version(&["skin", "nails"], &[0, 1]),
        version(&["nails", "skin"], &[0, 1]),
        version(&["lips", "skin", "nails"], &[1, 2, 0]),
        version(&["nails", "lips", "skin"], &[2, 0, 1]),
    ];
    assert_eq!(shown_slots(&versions[2]), shown_slots(&versions[3]));
    for before in &versions {
        for after in &versions {
            let changes = compare(before, after).unwrap();
            assert_eq!(before.apply(&changes).unwrap(), *after);
        }
    }
}

#[test]
fn taking_a_slot_back_leaves_later_slots_to_their_faces() {
    let mut before = sample();
    show(&mut before, &["skin", "nails"], &[0, 1]);
    let mut added = before.clone();
    show(&mut added, &["lips", "skin", "nails"], &[1, 2]);
    torso(&mut added).mesh.face_materials.edit()[0] = 0;
    let mut later = added.clone();
    show(&mut later, &["lips", "skin", "nails", "scar"], &[1, 2]);
    torso(&mut later).mesh.face_materials.edit()[0] = 0;
    torso(&mut later).mesh.face_materials.edit()[1] = 3;

    let back = compare(&before, &added).unwrap().inverted();
    let mut expected = shown_slots(&before);
    expected[1] = key("scar");
    assert_eq!(shown_slots(&later.apply(&back).unwrap()), expected);

    torso(&mut later).mesh.face_materials.edit()[1] = 0;
    let refused = later.apply(&back);
    assert!(matches!(refused, Err(PatchError::Incomplete { .. })));
}

#[test]
fn items_return_to_their_place() {
    let before = sample();
    let mut after = before.clone();
    after.body.skeleton.groups[0].bones.remove(0);
    let changes = compare(&before, &after).unwrap();
    assert_eq!(before.apply(&changes).unwrap(), after);
    assert_eq!(after.apply(&changes.inverted()).unwrap(), before);
}

#[test]
fn channels_and_animations_come_and_go_with_their_frames() {
    let before = sample();
    let mut fewer = before.clone();
    fewer
        .animations
        .get_mut(&key("nod"))
        .unwrap()
        .channels
        .remove(0);
    let mut none = before.clone();
    none.animations.clear();
    for after in [fewer, none] {
        let changes = compare(&before, &after).unwrap();
        assert_eq!(before.apply(&changes).unwrap(), after);
        assert_eq!(after.apply(&changes.inverted()).unwrap(), before);
    }
}

#[test]
fn deleted_point_does_not_touch_its_neighbours() {
    let before = sample();
    let mut after = before.clone();
    let mesh = &mut torso(&mut after).mesh;
    let mut polymesh = mesh.to_polymesh();
    let mut keep = vec![true; polymesh.point_count()];
    keep[0] = false;
    polymesh.retain_points(&keep);
    *mesh = mesh.with_edits(&polymesh).unwrap();
    let changes = compare(&before, &after).unwrap();
    let positions = changes.meshes[0]
        .columns
        .iter()
        .find(|column| column.column == "positions")
        .unwrap();
    assert_eq!(positions.rows.len(), 1);
    assert_eq!(before.apply(&changes).unwrap(), after);
}

#[test]
fn every_pinned_corner_of_a_face_changes() {
    let before = sample();
    let mut after = before.clone();
    let mesh = &mut torso(&mut after).mesh;
    let mut polymesh = mesh.to_polymesh();
    polymesh.uv_pins_mut("base").fill(true);
    *mesh = mesh.with_edits(&polymesh).unwrap();
    let changes = compare(&before, &after).unwrap();
    assert_eq!(before.apply(&changes).unwrap(), after);
    assert_eq!(after.apply(&changes.inverted()).unwrap(), before);
}

#[test]
fn list_edits_name_their_items() {
    let before = sample();
    let mut after = before.clone();
    after.body.skeleton.bones[1].name = "頭".to_owned();
    after.body.skeleton.bones.swap(1, 2);
    let changes = compare(&before, &after).unwrap();
    let paths: Vec<Vec<Step>> = changes.documents[0]
        .changes
        .iter()
        .map(|change| change.path.clone())
        .collect();
    assert_eq!(
        paths,
        [
            vec![
                Step::Field("bones".to_owned()),
                Step::Item("head".to_owned()),
                Step::Field("name".to_owned()),
            ],
            vec![Step::Field("bones".to_owned()), Step::Order],
        ]
    );
    assert_eq!(changes.documents[0].changes[0].after, Some(json!("頭")));
    assert_eq!(before.apply(&changes).unwrap(), after);
}

type Edits = Vec<(u8, usize)>;

fn edits(source: &mut Source) -> Edits {
    source.vec(1..=5, |source| (source.int(0..=24u8), source.below(1000)))
}

fn edit(document: &mut Document, edits: &Edits) {
    for &(kind, seed) in edits {
        match kind {
            0 => {
                let positions = &mut torso(document).mesh.positions;
                let at = seed % positions.len();
                positions.edit()[at] += Vec3::splat((1 + seed % 9) as f32 * 0.1);
            }
            1 => {
                let mesh = &mut torso(document).mesh;
                let mut polymesh = mesh.to_polymesh();
                let mut keep = vec![true; polymesh.face_count()];
                if keep.len() > 2 {
                    let at = seed % keep.len();
                    keep[at] = false;
                }
                polymesh.retain_faces(&keep);
                *mesh = mesh.with_edits(&polymesh).unwrap();
            }
            2 => {
                let mesh = &mut torso(document).mesh;
                let mut polymesh = mesh.to_polymesh();
                polymesh.push_interpolated(Domain::Point, &[(0, 0.5), (1, 0.5)]);
                *mesh = mesh.with_edits(&polymesh).unwrap();
            }
            3 => {
                let map = &mut torso(document).mesh.uv_maps[0].values;
                let at = seed % map.len();
                map.edit()[at] += Vec2::ONE;
            }
            4 => {
                let morphs = &mut torso(document).mesh.morphs;
                if morphs.len() > 1 {
                    morphs.swap(0, 1);
                }
            }
            5 => document.info.name.push('x'),
            6 => {
                let tie = part("uniform/tie");
                let uniform = document.outfits.get_mut(&key("uniform")).unwrap();
                if !uniform.definition.optional.remove(&tie) {
                    uniform.definition.optional.insert(tie);
                }
            }
            7 => {
                let skirt = document.part_mut(&part("uniform/skirt")).unwrap();
                skirt.definition.layer += 1;
                let weights = skirt.mesh.weights.as_mut().unwrap();
                if !weights.joints.contains(&element("body#head")) {
                    weights.joints.insert(0, element("body#head"));
                    for bone in weights.bones.edit().iter_mut() {
                        *bone += 1;
                    }
                }
            }
            8 => {
                let copy = part("summer/extra");
                if document.part(&copy).is_none() {
                    document.copy_part(&part("uniform/skirt"), &copy).unwrap();
                } else {
                    document.remove_part(&copy).unwrap();
                }
            }
            9 => {
                document
                    .body
                    .materials
                    .images
                    .get_mut(&key("cloth"))
                    .unwrap()
                    .bytes = b"\x89PNG\r\n\x1a\nother".as_slice().into();
            }
            10 => {
                torso(document)
                    .mesh
                    .regions
                    .get_mut(&key("chest"))
                    .unwrap()
                    .faces = Vec::new().into();
            }
            11 => {
                let mesh = &mut torso(document).mesh;
                let mut polymesh = mesh.to_polymesh();
                let pins = polymesh.uv_pins_mut("base");
                if !pins.is_empty() {
                    let at = seed % pins.len();
                    pins[at] = !pins[at];
                }
                *mesh = mesh.with_edits(&polymesh).unwrap();
            }
            12 => {
                if let Some(path) = torso(document).mesh.paths.get_mut(&key("collar")) {
                    path.points.edit().reverse();
                }
            }
            13 => document.body.skeleton.bones[2].translation += Vec3::X,
            14 => {
                let mesh = &mut torso(document).mesh;
                let drawn = mesh.drawn_faces().into_iter();
                let mut order: Vec<u32> = drawn.map(|face| mesh.faces[face as usize]).collect();
                let by = seed % order.len();
                order.rotate_left(by);
                if order.is_sorted() {
                    order.clear();
                }
                mesh.draw_order = order.into();
            }
            15 => {
                let mesh = &mut torso(document).mesh;
                if mesh.face_count() > 2 {
                    let gone = mesh.faces[seed % mesh.face_count()];
                    *mesh = mesh.with_faces(|face| face != gone);
                }
            }
            16 => {
                let flags = &mut torso(document).mesh.edge_flags;
                if !flags.is_empty() {
                    let at = seed % flags.len();
                    flags.edit()[at] ^= EdgeFlags::SHARP.bits();
                }
            }
            17 => {
                let mesh = &mut torso(document).mesh;
                let face = mesh.faces[seed % mesh.face_count()];
                let mut flat = mesh.flat_faces.to_vec();
                match flat.binary_search(&face) {
                    Ok(at) => drop(flat.remove(at)),
                    Err(at) => flat.insert(at, face),
                }
                mesh.flat_faces = flat.into();
            }
            18 => {
                let mesh = &mut torso(document).mesh;
                let mut codes = mesh.skinning.to_vec();
                codes.resize(mesh.point_count(), 0);
                let at = seed % codes.len();
                if codes[at] != Skinning::Spherical as u8 {
                    codes[at] ^= Skinning::DualQuaternion as u8;
                }
                if codes.iter().all(|&code| code == 0) {
                    codes.clear();
                }
                mesh.skinning = codes.into();
            }
            19 => {
                let mesh = &mut torso(document).mesh;
                let mut scales = mesh.outline_scale.to_vec();
                scales.resize(mesh.point_count(), 1.0);
                let at = seed % scales.len();
                scales[at] = (seed % 3) as f32;
                if scales.iter().all(|&scale| scale == 1.0) {
                    scales.clear();
                }
                mesh.outline_scale = scales.into();
            }
            20 => {
                let mesh = &mut torso(document).mesh;
                let points = mesh.point_count();
                let weights = mesh.weights.as_mut().unwrap();
                let rows: Vec<Vec<(u16, f32)>> = (0..points)
                    .map(|point| match point == seed % points {
                        true => vec![((seed % weights.joints.len()) as u16, 0.5)],
                        false => weights.row(point).collect(),
                    })
                    .collect();
                *weights = Weights::from_rows(weights.joints.clone(), rows);
            }
            21 => {
                let smile = torso(document).mesh.morphs.iter_mut();
                let smile = smile.filter(|morph| morph.key == key("smile"));
                for morph in smile {
                    if morph.between.remove(&key("half")).is_none() {
                        let half = InBetween {
                            weight: 0.25,
                            shape: morph.shape.clone(),
                        };
                        morph.between.insert(key("half"), half);
                    }
                }
            }
            22 => {
                let mesh = &mut torso(document).mesh;
                if mesh.attributes.remove(&key("paint")).is_none() {
                    let paint = Attribute {
                        name: "paint".to_owned(),
                        on: ElementKind::Corner,
                        values: AttributeValues::Bool(
                            (0..mesh.corner_count())
                                .map(|corner| u8::from(corner % 3 == 0))
                                .collect(),
                        ),
                    };
                    mesh.attributes.insert(key("paint"), paint);
                }
            }
            23 => {
                let mesh = &mut torso(document).mesh;
                let on = match mesh.colors[0].on {
                    ElementKind::Point => ElementKind::Corner,
                    _ => ElementKind::Point,
                };
                let mut corners = mesh.corner_ids();
                corners.sort_unstable();
                corners.truncate(1 + seed % 5);
                let tint = match on {
                    ElementKind::Point => ColorDeltas::Points {
                        points: mesh.points[..1].to_vec().into(),
                        values: vec![Vec4::X].into(),
                    },
                    _ => ColorDeltas::Corners(CornerDeltas {
                        values: vec![Vec4::Y; corners.len()].into(),
                        corners: corners.into(),
                    }),
                };
                for morph in &mut mesh.morphs {
                    let between = morph.between.values_mut();
                    let shapes = between.map(|between| &mut between.shape);
                    for shape in shapes.chain([&mut morph.shape]) {
                        if !shape.colors.is_empty() {
                            shape.colors.insert(key("tint"), tint.clone());
                        }
                    }
                }
                let count = mesh.element_count(on);
                mesh.colors[0].on = on;
                mesh.colors[0].values = (0..count).map(|at| Vec4::splat((at % 7) as f32)).collect();
            }
            _ => {
                torso(document).definition.materials.reverse();
                document.body.skeleton.groups[0].bones.reverse();
            }
        }
    }
}

#[test]
fn changes_apply_and_lead_back() {
    let base = sample();
    let pair = |source: &mut Source| (edits(source), edits(source));
    check(pair, |(first, second)| {
        let mut before = base.clone();
        edit(&mut before, &first);
        let mut after = before.clone();
        edit(&mut after, &second);
        let changes = compare(&before, &after).unwrap();
        let patched = before.apply(&changes).unwrap();
        assert_eq!(patched.fingerprint().unwrap(), after.fingerprint().unwrap());
        let restored = after.apply(&changes.inverted()).unwrap();
        assert_eq!(
            restored.fingerprint().unwrap(),
            before.fingerprint().unwrap()
        );
    });
}

#[test]
fn branches_without_conflicts_join() {
    let base = sample();
    let pair = |source: &mut Source| (edits(source), edits(source));
    check(pair, |(first, second)| {
        let (mut ours, mut theirs) = (base.clone(), base.clone());
        edit(&mut ours, &first);
        edit(&mut theirs, &second);
        let branches = compare_branches(&base, &ours, &theirs).unwrap();
        if branches.conflicts.is_empty() {
            let joined = ours.apply(&branches.theirs);
            assert!(
                !matches!(joined, Err(PatchError::Conflict { .. })),
                "{joined:?}"
            );
        }
    });
}

#[test]
fn changes_apply_beside_unrelated_edits() {
    let base = sample();
    let mut ours = base.clone();
    ours.info.name = "ours".to_owned();
    torso(&mut ours).mesh.positions.edit()[7] += Vec3::X;
    let mut theirs = base.clone();
    torso(&mut theirs).mesh.positions.edit()[3] += Vec3::Y;
    let changes = compare(&base, &theirs).unwrap();
    let joined = ours.apply(&changes).unwrap();
    let positions = &joined.part(&part("body/torso")).unwrap().mesh.positions;
    let old = &base.part(&part("body/torso")).unwrap().mesh.positions;
    assert_eq!(positions[7], old[7] + Vec3::X);
    assert_eq!(positions[3], old[3] + Vec3::Y);
    assert_eq!(joined.info.name, "ours");

    torso(&mut ours).mesh.positions.edit()[3] += Vec3::X;
    let refused = ours.apply(&changes);
    assert!(matches!(refused, Err(PatchError::Conflict { .. })));
}

#[test]
fn branches_join_with_new_points_on_both_sides() {
    let base = sample();
    let grown = |by: f32| {
        let mut branch = base.clone();
        let mesh = &mut torso(&mut branch).mesh;
        let mut polymesh = mesh.to_polymesh();
        polymesh.push_interpolated(Domain::Point, &[(0, by), (1, 1.0 - by)]);
        *mesh = mesh.with_edits(&polymesh).unwrap();
        branch
    };
    let (mut ours, mut theirs) = (grown(0.25), grown(0.75));
    ours.info.name = "same".to_owned();
    theirs.info.name = "same".to_owned();
    let branches = compare_branches(&base, &ours, &theirs).unwrap();
    assert!(branches.conflicts.is_empty(), "{:?}", branches.conflicts);
    let joined = ours.apply(&branches.theirs).unwrap();
    let count = |document: &Document| {
        document
            .part(&part("body/torso"))
            .unwrap()
            .mesh
            .point_count()
    };
    assert_eq!(count(&joined), count(&base) + 2);

    theirs.info.name = "other".to_owned();
    let branches = compare_branches(&base, &ours, &theirs).unwrap();
    assert_eq!(branches.conflicts[0].place, "model.json.name");
}
