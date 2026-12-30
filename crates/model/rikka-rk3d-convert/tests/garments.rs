use rikka_mmd::Pmx;
use rikka_model_core::glam::Vec3;
use rikka_model_core::{
    Fabric, FastenerKind, Garments, HeldTo, Holding, ModelFile, Sliders, Submesh,
};
use rikka_physics_tailor::{
    ClothSettings, FIXED_BY_HAND, FastenerSettings, Role, Strength, VertexKey,
};
use rikka_rk3d::{
    Closure, ClothPoint, Document, ElementRef, Fastener, Garment, Hold, HoldTo, Key, Opening,
    Overwrite, PartRef, Path, Region,
};
use rikka_rk3d_convert::{
    FromFile, FromModel, from_model, keep_cloth_settings, save_cloth_settings, show,
};

use crate::support::{AVATAR, MIKU, asset, document, key, registry};

fn cloth_part(document: &Document) -> PartRef {
    let mut parts = document.parts();
    parts
        .find(|(_, part)| part.definition.garment.is_some())
        .map(|(place, _)| place)
        .expect("clothes that hang")
}

fn point(path: &str, at: f32) -> ClothPoint {
    ClothPoint {
        path: ElementRef::local(key(path)),
        at,
    }
}

fn fastened(name: &str) -> (Document, PartRef) {
    let mut document = document(name);
    let place = cloth_part(&document);
    let part = document.part_mut(&place).unwrap();
    let mesh = &mut part.mesh;
    let runs: Vec<Vec<u32>> = [0, 1]
        .map(|face| {
            let corners = &mesh.corners[mesh.face_corners(face * 40)];
            corners
                .iter()
                .map(|&point| mesh.points[point as usize])
                .collect()
        })
        .into();
    for (name, points) in ["left", "right"].into_iter().zip(runs) {
        let path = Path {
            name: name.to_owned(),
            points: points.into(),
        };
        mesh.paths.insert(key(name), path);
    }
    let region = Region {
        name: "Waist".to_owned(),
        faces: mesh.faces[..60].to_vec().into(),
    };
    mesh.regions.insert(key("waist"), region);
    let mut garment = Garment::new(Fabric::COTTON);
    garment.holds.push(Hold {
        key: key("waist"),
        region: ElementRef::local(key("waist")),
        to: HoldTo::Body,
        how: Holding::Fixed,
    });
    garment.openings.push(Opening {
        key: key("front"),
        name: "Front".to_owned(),
        edges: ["left", "right"].map(|side| ElementRef::local(key(side))),
    });
    let fastener = |name: &str, closure: Closure| Fastener {
        key: key(name),
        name: name.to_owned(),
        shown: None,
        strength: Some(20.0),
        closure,
    };
    garment.fasteners = vec![
        fastener(
            "button",
            Closure::Button {
                on: point("left", 0.0),
                hole: point("right", 0.0),
            },
        ),
        fastener(
            "zip",
            Closure::Zipper {
                opening: key("front"),
                sliders: Sliders::Two,
            },
        ),
    ];
    part.definition.garment = Some(garment);
    (document, place)
}

fn shown_garments(document: &Document, outfit: Option<&Key>) -> Garments {
    let shown = show(document, outfit).unwrap();
    shown.model.extensions.get::<Garments>().unwrap().clone()
}

#[test]
fn clothes_that_hang_become_cloth_and_say_what_holds_them() {
    let (document, place) = fastened(MIKU);
    let shown = show(&document, document.info.default_outfit.as_ref()).unwrap();
    let garments = shown.model.extensions.get::<Garments>().unwrap();
    let own = garments
        .garments
        .iter()
        .find(|garment| garment.name == place.to_string())
        .unwrap();
    assert_eq!(own.holds[0].to, HeldTo::Body);
    assert!(!own.holds[0].vertices.is_empty());
    let [button, zip] = &own.fasteners[..] else {
        panic!("two fasteners");
    };
    assert_eq!((button.kind, button.links.len()), (FastenerKind::Button, 1));
    assert_eq!(zip.kind, FastenerKind::Zipper(Sliders::Two));
    assert!(zip.links.iter().all(|link| (0.0..=1.0).contains(&link.at)));
    let mesh = shown.model.node(own.node).mesh.unwrap();
    let positions = &shown.model.mesh(mesh).vertices.positions;
    let source = &document.part(&place).unwrap().mesh;
    let points = &shown.points[&place];
    assert_eq!(points.len(), own.count as usize);
    for (vertex, &point) in points.iter().enumerate().step_by(97) {
        let shown: Vec3 = positions[own.first as usize + vertex];
        assert!(shown.distance(source.positions[point as usize]) < 1e-4);
    }
}

#[test]
fn every_point_of_a_tape_sticks_to_the_nearest_one_across() {
    let (mut document, place) = fastened(MIKU);
    let part = document.part_mut(&place).unwrap();
    let (low, high) = part.mesh.faces.split_at(part.mesh.face_count() / 2);
    let halves = [("low", low.to_vec()), ("high", high.to_vec())];
    for (name, faces) in halves {
        let region = Region {
            name: name.to_owned(),
            faces: faces.into(),
        };
        part.mesh.regions.insert(key(name), region);
    }
    let tape = Closure::Tape {
        sides: ["low", "high"].map(|side| ElementRef::local(key(side))),
    };
    let garment = part.definition.garment.as_mut().unwrap();
    garment.fasteners.truncate(1);
    garment.fasteners[0].closure = tape;
    let shown = show(&document, document.info.default_outfit.as_ref()).unwrap();
    let garments = shown.model.extensions.get::<Garments>().unwrap();
    let own = garments
        .garments
        .iter()
        .find(|garment| garment.name == place.to_string())
        .unwrap();
    let mesh = shown.model.node(own.node).mesh.unwrap();
    let positions = &shown.model.mesh(mesh).vertices.positions[own.first as usize..];
    let across: Vec<u32> = {
        let mesh = &document.part(&place).unwrap().mesh;
        let points = mesh.region_points(&key("high"));
        let is_across = |vertex: &u32| {
            let point = shown.points[&place][*vertex as usize];
            points.contains(&point)
        };
        (0..own.count).filter(is_across).collect()
    };
    let links = &own.fasteners[0].links;
    assert!(!links.is_empty());
    for link in links.iter().step_by(37) {
        let from = positions[link.from as usize];
        let apart = |vertex: u32| from.distance(positions[vertex as usize]);
        let nearest = across.iter().map(|&vertex| apart(vertex));
        assert_eq!(apart(link.to.vertex), nearest.fold(f32::MAX, f32::min));
    }
}

#[test]
fn what_a_person_sets_is_kept_in_the_document_and_shows_again() {
    let (mut document, place) = fastened(MIKU);
    let outfit = document.info.default_outfit.clone();
    let before = shown_garments(&document, outfit.as_ref());
    let own = before
        .garments
        .iter()
        .find(|garment| garment.name == place.to_string())
        .unwrap();
    let mut settings = ClothSettings::new();
    settings.set_fabric(&own.name, Some(Fabric::SILK));
    settings.set_fastener(
        &own.fasteners[0].name,
        FastenerSettings {
            strength: Some(Strength::Endless),
            place: Some(1.0),
        },
    );
    for &vertex in &own.holds[0].vertices {
        let at = VertexKey::new(own.node, own.first + vertex);
        settings.paint_role(at, Some(Role::Free));
    }
    for vertex in own.count / 2..own.count {
        let at = VertexKey::new(own.node, own.first + vertex);
        settings.paint_role(at, Some(Role::Pinned));
    }
    let kept = keep_cloth_settings(&mut document, outfit.as_ref(), &settings).unwrap();
    assert_eq!(kept, std::slice::from_ref(&place));
    assert!(document.validate().is_empty());
    let garment = document.part(&place).unwrap().definition.garment.as_ref();
    let garment = garment.unwrap();
    assert_eq!(garment.fabric, Fabric::SILK);
    assert_eq!(garment.fasteners[0].strength, None);
    let Closure::Button { on, hole } = &garment.fasteners[0].closure else {
        panic!("still a button");
    };
    assert_eq!((on.at, hole.at), (1.0, 1.0));
    let after = shown_garments(&document, outfit.as_ref());
    let own = after
        .garments
        .iter()
        .find(|garment| garment.name == place.to_string())
        .unwrap();
    let by_hand = own.holds.iter().find(|hold| hold.name == FIXED_BY_HAND);
    assert!(!by_hand.unwrap().vertices.is_empty());
    let once = document.clone();
    keep_cloth_settings(&mut document, outfit.as_ref(), &settings).unwrap();
    assert_eq!(
        once.part(&place).unwrap().definition,
        document.part(&place).unwrap().definition,
        "keeping the same again changes nothing"
    );
}

#[test]
fn loosening_a_hold_leaves_the_fabric_in_the_same_place_alone() {
    let (mut document, place) = fastened(MIKU);
    let waist = ElementRef::local(key("waist"));
    let part = document.part_mut(&place).unwrap();
    let garment = part.definition.garment.as_mut().unwrap();
    garment.fabrics.insert(waist.clone(), Fabric::DENIM);
    let lined = part.mesh.regions[&waist.key].clone();
    let outfit = document.info.default_outfit.clone();
    let before = shown_garments(&document, outfit.as_ref());
    let own = before
        .garments
        .iter()
        .find(|garment| garment.name == place.to_string())
        .unwrap();
    let mut settings = ClothSettings::new();
    let held = &own.holds[0].vertices;
    for &vertex in &held[..held.len() / 2] {
        let at = VertexKey::new(own.node, own.first + vertex);
        settings.paint_role(at, Some(Role::Free));
    }
    keep_cloth_settings(&mut document, outfit.as_ref(), &settings).unwrap();
    assert!(document.validate().is_empty());
    let part = document.part(&place).unwrap();
    assert_eq!(part.mesh.regions[&waist.key], lined);
    let hold = &part.definition.garment.as_ref().unwrap().holds[0];
    assert_ne!(hold.region, waist);
    assert!(part.mesh.regions[&hold.region.key].faces.len() < lined.faces.len());
}

#[test]
fn saved_settings_stay_in_a_model_file_and_leave_others_alone() {
    let folder = tempfile::tempdir().unwrap();
    let (document, place) = fastened(MIKU);
    let path = folder.path().join("miku.rk3d");
    document.save(&path, Overwrite::Never).unwrap();
    let mut settings = ClothSettings::new();
    settings.set_fabric(&place.to_string(), Some(Fabric::DENIM));
    let file = ModelFile::new(&path);
    let saved = save_cloth_settings(&file, registry(), &settings).unwrap();
    assert_eq!(saved, path);
    let read = Document::load(&path).unwrap().document;
    let garment = read.part(&place).unwrap().definition.garment.as_ref();
    assert_eq!(garment.unwrap().fabric, Fabric::DENIM);

    let source = folder.path().join("figure.pmx");
    std::fs::copy(asset(MIKU), &source).unwrap();
    let before = std::fs::read(&source).unwrap();
    let file = ModelFile::new(&source);
    let names: Vec<_> = (0..2)
        .map(|_| save_cloth_settings(&file, registry(), &ClothSettings::new()).unwrap())
        .collect();
    assert_eq!(
        names,
        ["figure.rk3d", "figure 2.rk3d"].map(|name| folder.path().join(name))
    );
    assert_eq!(std::fs::read(&source).unwrap(), before);
    assert!(Document::load(&names[1]).is_ok());
}

#[test]
fn settings_made_on_a_figure_go_into_its_document() {
    let convert = |settings: ClothSettings| {
        FromFile::new(&ModelFile::new(asset(MIKU)), registry())
            .cloth_settings(settings)
            .convert()
            .unwrap()
            .document
    };
    let plain = convert(ClothSettings::new());
    let place = cloth_part(&plain);
    let own = shown_garments(&plain, plain.info.default_outfit.as_ref());
    let free = own.garments[0].count;
    let model = crate::support::imported(MIKU);
    let mut settings = ClothSettings::new();
    for (index, node) in model.nodes.iter().enumerate() {
        let Some(mesh) = node.mesh else { continue };
        for vertex in 0..model.mesh(mesh).vertices.positions.len() as u32 {
            let at = VertexKey::new(rikka_model_core::NodeId(index as u32), vertex);
            settings.paint_role(at, Some(Role::Pinned));
        }
    }
    let stiff = convert(settings);
    assert!(free > 0);
    let part = stiff.part(&place);
    assert!(
        part.is_none_or(|part| part.definition.garment.is_none()),
        "what is painted as held everywhere is no cloth"
    );
}

#[test]
fn a_skirt_is_cloth_whatever_its_materials_are_called() {
    let mut model = crate::support::imported(MIKU);
    for (index, material) in model.materials.iter_mut().enumerate() {
        material.name = format!("m{index}");
    }
    let names: Vec<String> = model
        .materials
        .iter()
        .map(|held| held.name.clone())
        .collect();
    let pmx = model.extensions.get_mut::<Pmx>().unwrap();
    for (material, name) in pmx.materials.iter_mut().zip(names) {
        material.name = name;
        material.english_name.clear();
    }
    let document = from_model(&model, &FromModel::new("Miku"))
        .unwrap()
        .document;
    let place = cloth_part(&document);
    assert!(document.part(&place).unwrap().definition.slot.is_garment());
    let bones = document
        .parts()
        .flat_map(|(_, part)| &part.definition.bones);
    let bones = document.body.skeleton.bones.iter().chain(bones);
    let of_skirt = bones.filter(|bone| bone.name.starts_with("スカート_4"));
    assert_eq!(of_skirt.count(), 0, "cloth needs no bones");
    let shown = shown_garments(&document, document.info.default_outfit.as_ref());
    let free = shown.garments.iter().any(|garment| {
        let held: usize = garment.holds.iter().map(|hold| hold.vertices.len()).sum();
        held > 0 && held < garment.count as usize
    });
    assert!(free, "the skirt hangs from where it is held");
}

#[test]
fn hair_that_ends_in_an_ornament_keeps_its_bones_together() {
    const TIPS: f32 = 0.9;
    let mut model = crate::support::imported(MIKU);
    let hair = model.materials.iter().position(|held| held.name == "髮");
    let hair = hair.expect("hair") as u32;
    let mesh = model
        .meshes
        .iter_mut()
        .find(|mesh| mesh.submeshes.len() > 1)
        .unwrap();
    let of_hair = |part: &Submesh| part.material.is_some_and(|material| material.0 == hair);
    let at = mesh.submeshes.iter().position(of_hair).unwrap();
    let (first, count) = (
        mesh.submeshes[at].first_index as usize,
        mesh.submeshes[at].index_count as usize,
    );
    let positions = &mesh.vertices.positions;
    let (mut kept, mut tips) = (Vec::new(), Vec::new());
    for triangle in mesh.indices[first..first + count].chunks(3) {
        let is_tip = positions[triangle[0] as usize].y < TIPS;
        if is_tip { &mut tips } else { &mut kept }.extend_from_slice(triangle);
    }
    assert!(!tips.is_empty() && !kept.is_empty());
    let moved = tips.len() as u32;
    kept.extend(tips);
    mesh.indices[first..first + count].copy_from_slice(&kept);
    mesh.submeshes[at].index_count -= moved;
    let next = &mut mesh.submeshes[at + 1];
    next.first_index -= moved;
    next.index_count += moved;
    let made = from_model(&model, &FromModel::new("Miku"));
    assert!(made.is_ok(), "{:?}", made.err());
}

#[test]
fn hair_keeps_its_bones_when_clothes_become_cloth() {
    let document = document(AVATAR);
    cloth_part(&document);
    let hair = document
        .parts()
        .any(|(_, part)| !part.definition.swings.is_empty() && part.definition.garment.is_none());
    assert!(hair, "the avatar's hair swings");
}
