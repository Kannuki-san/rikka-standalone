use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use ade_model_project::{Anchor, Error, Project, Reference};
use glam::{Quat, Vec2, Vec3};
use rikka_model_core::{Bounds, PartSlot};
use rikka_polymesh::Polymesh;
use rikka_rk3d::{
    Document, ElementRef, Key, Lineage, Material, Mesh, ModelId, ModelInfo, ModelKind, Owner, Part,
    PartDefinition, PartMaterial, PartRef,
};

const MODEL: &str = "03030303030303030303030303030303";

fn document(names: &[&str]) -> Document {
    let mut document = Document::new(ModelInfo::new(ModelId([3; 16]), ModelKind::Prop, "Thing"));
    for (index, name) in names.iter().enumerate() {
        let points = vec![Vec3::ZERO, Vec3::X, Vec3::Y * (index + 1) as f32];
        let mesh = Polymesh::from_polygons(points, [[0, 1, 2]]);
        let paint = Key::new("paint").unwrap();
        let materials = &mut document.body.materials.materials;
        materials
            .entry(paint.clone())
            .or_insert(Material::new("Paint"));
        let part = Part::new(
            PartDefinition {
                materials: vec![PartMaterial {
                    key: paint.clone(),
                    material: ElementRef::body(paint),
                    order: 0,
                }],
                ..PartDefinition::new(*name, PartSlot::Other)
            },
            Mesh::from_polymesh(&mesh, Lineage([index as u8 + 1; 16])),
        );
        let key = Key::new(name).unwrap();
        let place = PartRef::new(Owner::Body, key.clone());
        document.body.definition.wear.insert(place);
        document.body.parts.insert(key, Arc::new(part));
    }
    document
}

fn names(project: &Project) -> Vec<String> {
    project
        .document()
        .body
        .parts
        .keys()
        .map(ToString::to_string)
        .collect()
}

fn picture() -> Arc<[u8]> {
    let mut pixels = vec![255u8; 100 * 200 * 4];
    for y in 20..180 {
        for x in 30..70 {
            pixels[(y * 100 + x) * 4..][..3].copy_from_slice(&[20, 40, 60]);
        }
    }
    let image = rikka_image::Image::from_rgba8(100, 200, pixels).unwrap();
    image.encode(rikka_image::Png).unwrap().into()
}

#[test]
fn undone_work_comes_back_after_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("thing.rk3d");
    let history = folder.path().join("history");
    let mut project = Project::begin(document(&["a"]), "New", &history).unwrap();
    assert!(project.is_modified());
    project.save(Some(&path), false).unwrap();
    assert!(!project.is_modified());
    let reference = Reference::new(
        "Sheet",
        picture(),
        Quat::IDENTITY,
        None,
        Bounds::from_points([Vec3::ZERO, Vec3::ONE]),
    );
    let references = BTreeMap::from([(Key::new("sheet").unwrap(), reference.unwrap())]);
    assert!(
        project
            .change("Add b", document(&["a", "b"]), references.clone())
            .unwrap()
    );
    assert!(
        !project
            .change("Nothing", document(&["a", "b"]), references)
            .unwrap()
    );
    drop(project);

    let mut project = Project::open(&path, "Opened", &history).unwrap();
    assert_eq!(names(&project), ["a"]);
    let entries = project.history();
    assert_eq!((entries.len(), project.current()), (2, 0));
    assert!(entries[0].is_saved && !entries[1].is_saved);
    project.travel(1).unwrap();
    assert_eq!(names(&project), ["a", "b"]);
    assert_eq!(project.references().len(), 1);
    let first = project.version(0).unwrap();
    assert_ne!(*first, **project.document());
    assert!(matches!(project.travel(2), Err(Error::NoEntry { .. })));
}

#[test]
fn a_change_after_undo_starts_another_line() {
    let folder = tempfile::tempdir().unwrap();
    let mut project = Project::begin(document(&["a"]), "New", folder.path()).unwrap();
    for (name, parts) in [("Two", &["a", "b"][..]), ("Three", &["a", "b", "c"][..])] {
        project
            .change(name, document(parts), BTreeMap::new())
            .unwrap();
    }
    project.travel(0).unwrap();
    project
        .change("Other", document(&["d"]), BTreeMap::new())
        .unwrap();
    let history = project.history();
    let entries: Vec<_> = history
        .iter()
        .map(|entry| (entry.name.as_str(), entry.parent))
        .collect();
    let expected = [
        ("New", None),
        ("Two", Some(0)),
        ("Three", Some(1)),
        ("Other", Some(0)),
    ];
    assert_eq!((&entries[..], project.current()), (&expected[..], 3));
    assert_eq!((project.earlier(9), project.later(1)), (Some(0), None));
    project.travel(2).unwrap();
    assert_eq!(names(&project), ["a", "b", "c"]);
    project.travel(0).unwrap();
    assert_eq!((project.later(1), project.later(9)), (Some(1), Some(2)));
}

#[test]
fn one_change_is_taken_back_and_one_part_restored() {
    let folder = tempfile::tempdir().unwrap();
    let mut project = Project::begin(document(&["a"]), "New", folder.path()).unwrap();
    let mut change = |edit: &dyn Fn(&mut Document)| {
        let mut document = (**project.document()).clone();
        edit(&mut document);
        project.change("Edit", document, BTreeMap::new()).unwrap();
    };
    let taller = |document: &mut Document| {
        let place = PartRef::new(Owner::Body, Key::new("a").unwrap());
        let part = document.part_mut(&place).unwrap();
        part.mesh.positions.edit()[2].y += 1.0;
    };
    change(&taller);
    change(&|document| {
        document.info.name = "Renamed".to_owned();
    });
    let without = project.without(1).unwrap();
    assert_eq!(without.info.name, "Renamed");
    assert_eq!(without.body.parts, project.version(0).unwrap().body.parts);

    let place = PartRef::new(Owner::Body, Key::new("a").unwrap());
    let restored = project.with_part_of(0, &place).unwrap();
    assert_eq!(restored, without);

    let mut later = (**project.document()).clone();
    taller(&mut later);
    project.change("Edit", later, BTreeMap::new()).unwrap();
    assert!(matches!(project.without(1), Err(Error::BuiltUpon(_))));
    assert!(matches!(project.without(0), Err(Error::NothingBefore(0))));
}

#[test]
fn a_model_belongs_to_one_project_at_a_time() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("thing.rk3d");
    let copy = folder.path().join("copy.rk3d");
    let history = folder.path().join("history");
    let mut project = Project::begin(document(&["a"]), "New", &history).unwrap();
    project.save(Some(&path), false).unwrap();
    project.save(Some(&copy), false).unwrap();
    let other = Project::open(&path, "Opened", &history);
    assert!(matches!(other, Err(Error::InUse)));
    project.turn_to(&path, "Opened").unwrap();
    assert_eq!(project.path(), Some(&*path));
    drop(project);
    Project::open(&path, "Opened", &history).unwrap();
}

fn pieces(folder: &Path) -> usize {
    let entries = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path());
    entries
        .map(|path| if path.is_dir() { pieces(&path) } else { 1 })
        .sum()
}

#[test]
fn opening_clears_what_no_version_needs_any_more() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("thing.rk3d");
    let history = folder.path().join("history");
    let mut project = Project::begin(document(&["a"]), "New", &history).unwrap();
    project.save(Some(&path), false).unwrap();
    project
        .change("Two", document(&["a", "b"]), BTreeMap::new())
        .unwrap();
    project.travel(0).unwrap();
    project
        .change(
            "Other",
            document(&["a"]),
            BTreeMap::from([(
                Key::new("sheet").unwrap(),
                Reference::new(
                    "Sheet",
                    picture(),
                    Quat::IDENTITY,
                    None,
                    Bounds::from_points([Vec3::ZERO, Vec3::ONE]),
                )
                .unwrap(),
            )]),
        )
        .unwrap();
    drop(project);
    let before = pieces(&history);
    std::fs::create_dir_all(history.join(MODEL).join("pieces/00")).unwrap();
    std::fs::write(history.join(MODEL).join("pieces/00/stray"), b"old").unwrap();
    let mut project = Project::open(&path, "Opened", &history).unwrap();
    assert_eq!(pieces(&history), before);
    project.travel(2).unwrap();
    assert_eq!(project.references().len(), 1);
}

#[test]
fn a_version_that_cannot_be_written_down_changes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let mut project = Project::begin(document(&["a"]), "New", folder.path()).unwrap();
    project
        .change("Two", document(&["a", "b"]), BTreeMap::new())
        .unwrap();
    project.travel(0).unwrap();
    let mut broken = document(&["c"]);
    broken.body.materials.materials.clear();
    assert!(project.change("Broken", broken, BTreeMap::new()).is_err());
    assert_eq!(project.history().len(), 2);
    project.travel(1).unwrap();
    assert_eq!(names(&project), ["a", "b"]);
}

#[test]
fn a_file_changed_by_someone_else_is_not_overwritten() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("thing.rk3d");
    let mut project = Project::begin(document(&["a"]), "New", folder.path()).unwrap();
    project.save(Some(&path), false).unwrap();
    document(&["z"])
        .save(&path, rikka_rk3d::Overwrite::Anything)
        .unwrap();
    project
        .change("Two", document(&["a", "b"]), BTreeMap::new())
        .unwrap();
    assert!(project.save(None, false).is_err());
    project.save(None, true).unwrap();
    assert_eq!(
        Document::load(&path).unwrap().document,
        **project.document()
    );
}

#[test]
fn a_picture_is_fitted_to_the_height_or_to_its_anchors() {
    let around = Bounds::from_points([Vec3::new(-0.5, 0.0, -0.2), Vec3::new(0.5, 1.6, 0.2)]);
    let fitted = Reference::new("Sheet", picture(), Quat::IDENTITY, None, around).unwrap();
    assert!((fitted.view.height - 2.0).abs() < 1e-4, "{:?}", fitted.view);
    assert!(fitted.view.center.distance(Vec3::new(0.0, 0.8, 0.0)) < 1e-4);
    let side = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let anchor = |x: f32, y: f32, at: Vec3| Anchor {
        pixel: Vec2::new(x, y),
        at,
    };
    let anchors = [
        anchor(50.0, 0.0, Vec3::new(0.0, 2.0, 0.1)),
        anchor(50.0, 100.0, Vec3::new(0.3, 1.0, 0.1)),
    ];
    let hung = Reference::new("Side", picture(), side, Some(anchors), around).unwrap();
    assert!((hung.view.width - 1.0).abs() < 1e-4);
    assert!((hung.view.center.y - 1.0).abs() < 1e-4 && (hung.view.center.z - 0.1).abs() < 1e-4);
}

#[test]
fn a_history_that_still_tells_who_made_a_version_is_read() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("thing.rk3d");
    let history = folder.path().join("history");
    let mut project = Project::begin(document(&["a"]), "New", &history).unwrap();
    project.save(Some(&path), false).unwrap();
    project
        .change("Two", document(&["a", "b"]), BTreeMap::new())
        .unwrap();
    drop(project);
    let journal = std::fs::read_dir(history.join(MODEL))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|kind| kind == "json"))
        .unwrap();
    let written = std::fs::read_to_string(&journal).unwrap();
    let authored = written.replace("\"made_at\"", "\"author\": \"person\", \"made_at\"");
    assert_ne!(written, authored);
    std::fs::write(&journal, authored).unwrap();
    let project = Project::open(&path, "Opened", &history).unwrap();
    assert_eq!(project.history().len(), 2);
}
