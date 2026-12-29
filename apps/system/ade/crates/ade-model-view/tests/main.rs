use std::sync::Arc;

use ade_model_edit::{Side, SightFrom, Step, Supplies, apply, bake};
use ade_model_project::Reference;
use ade_model_view::{Mode, Picture, Shot, Staged, Studio, Subject, compare, layout, rule, spot};
use glam::{Quat, Vec3};
use rikka_model_core::Bounds;
use rikka_rk3d::{Document, ModelId, ModelInfo, ModelKind, TextureSlot};
use rikka_spatial::Ray;
use rikka_types::PixelSize;
use serde_json::{Value, json};

const SIZE: PixelSize = PixelSize {
    width: 128,
    height: 128,
};

fn made(steps: Value) -> Document {
    let document = Document::new(ModelInfo::new(
        ModelId([1; 16]),
        ModelKind::Character,
        "Test",
    ));
    let steps: Vec<Step> = steps
        .as_array()
        .unwrap()
        .iter()
        .map(|step| {
            let mut fields = step.as_object().unwrap().clone();
            let op = fields.remove("op").unwrap();
            Step::read(op.as_str().unwrap(), fields).unwrap()
        })
        .collect();
    apply(&document, &steps, &Supplies::default())
        .unwrap_or_else(|refusal| panic!("{refusal:?}"))
        .document
}

fn board() -> Document {
    made(json!([
        { "op": "rig.bone", "bone": "hips", "at": [0, 0, 0], "tail": [0, 1, 0], "human": "hips" },
        { "op": "shape.box", "part": "body/board", "at": [0, 0, 0], "size": [1, 1, 0.1],
          "material": "paint", "bind": "hips" },
        { "op": "uv.unwrap", "part": "body/board", "angle": 40 },
        { "op": "material.set", "material": "paint", "outline": 0, "shade": "#ffffff" },
        { "op": "paint.layer", "material": "paint", "layer": "ground",
          "content": { "kind": "gradient", "from": [-0.5, 0, 0], "to": [0.5, 0, 0],
                       "colors": [[0.49, "#ff0000"], [0.51, "#0000ff"]] } },
    ]))
}

fn at(picture: &Picture, x: u32, y: u32) -> [u8; 3] {
    let start = ((y * picture.size.width + x) * 4) as usize;
    [
        picture.rgba[start],
        picture.rgba[start + 1],
        picture.rgba[start + 2],
    ]
}

#[test]
fn a_painted_board_looks_as_painted_from_the_front_and_mirrored_from_the_back() {
    let renderer = rikka_test_renderer::fluid_renderer("ade-model-view").unwrap();
    let (_lock, renderer) = renderer.split();
    let mut studio = Studio::with_renderer(renderer).unwrap();
    let mut document = board();
    assert_eq!(bake(&mut document, studio.compute()).unwrap().len(), 1);
    assert!(bake(&mut document, studio.compute()).unwrap().is_empty());
    let subject = Subject::new(Arc::new(document));
    let shot = |staged: &Staged, side: Side| {
        Shot::around(staged.bounds(), SightFrom::from(side).turn(), SIZE)
    };
    let staged = Staged::new(&subject).unwrap();
    let shots = [shot(&staged, Side::Front), shot(&staged, Side::Back)];
    let pictures = studio.shoot(staged, &shots).unwrap();
    let is_red = |[r, _, b]: [u8; 3]| r > b.saturating_add(40);
    let is_blue = |[r, _, b]: [u8; 3]| b > r.saturating_add(40);
    let (front, back) = (&pictures[0], &pictures[1]);
    assert!(
        is_red(at(front, 40, 64)) && is_blue(at(front, 90, 64)),
        "{:?} {:?}",
        at(front, 40, 64),
        at(front, 90, 64)
    );
    assert!(is_blue(at(back, 40, 64)) && is_red(at(back, 90, 64)));

    for mode in [
        Mode::Clay,
        Mode::Wire,
        Mode::Parts,
        Mode::Checker,
        Mode::Facing,
        Mode::Weights("body#hips".parse().unwrap()),
    ] {
        let subject = Subject {
            mode: mode.clone(),
            ..subject.clone()
        };
        let staged = Staged::new(&subject).unwrap();
        let shots = [shot(&staged, Side::Front)];
        let picture = studio.shoot(staged, &shots).unwrap().remove(0);
        let (middle, corner) = (at(&picture, 60, 60), at(&picture, 2, 2));
        assert_ne!(middle, corner, "{mode:?} shows nothing");
        if mode == Mode::Facing {
            assert!(is_blue(middle), "the outside is blue, not {middle:?}");
        }
    }

    let flat = layout(
        &subject.document,
        &"body#paint".parse().unwrap(),
        TextureSlot::BaseColor,
        256,
    );
    let flat = flat.unwrap();
    let colors = flat
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[0] > 200 && pixel[2] < 60)
        .count();
    assert!(colors > 500, "{colors}");
}

#[test]
fn a_uv_map_is_drawn_with_its_origin_at_the_lower_left() {
    let mut document = board();
    let board = "body/board".parse().unwrap();
    let mesh = &mut document.part_mut(&board).unwrap().mesh;
    for uv in mesh.uv_maps[0].values.edit().iter_mut() {
        uv.y *= 0.4;
    }
    let material = "body#paint".parse().unwrap();
    let flat = layout(&document, &material, TextureSlot::Matcap, 256).unwrap();
    let drawn = |rows: std::ops::Range<u32>| {
        rows.flat_map(|y| (0..256).map(move |x| (x, y)))
            .filter(|&(x, y)| at(&flat, x, y)[1] > 100)
            .count()
    };
    assert_eq!(drawn(0..150), 0);
    assert!(drawn(150..256) > 200);
}

#[test]
fn places_and_pixels_map_onto_each_other() {
    let turn = SightFrom {
        yaw: 35.0,
        pitch: 12.0,
    }
    .turn();
    let shot = Shot::around(
        Bounds::from_points([Vec3::new(-0.5, 0.0, -0.2), Vec3::new(0.5, 1.6, 0.2)]),
        turn,
        SIZE,
    );
    let at = shot.place(glam::Vec2::new(30.0, 90.0));
    assert!(shot.pixel(at).distance(glam::Vec2::new(30.0, 90.0)) < 1e-3);
    let left = SightFrom::from(Side::Left).turn();
    assert!(
        (left * Vec3::Z).distance(Vec3::X) < 1e-6,
        "the left is looked at from +x"
    );
    let top = SightFrom::from(Side::Top).turn();
    assert!((top * Vec3::Z).distance(Vec3::Y) < 1e-6);
}

#[test]
fn an_outline_is_measured_against_a_reference() {
    let mut pixels = vec![0u8; 100 * 100 * 4];
    for y in 0..100 {
        for x in 25..75 {
            pixels[(y * 100 + x) * 4..][..4].copy_from_slice(&[90, 90, 90, 255]);
        }
    }
    let image = rikka_image::Image::from_rgba8(100, 100, pixels).unwrap();
    let bytes: Arc<[u8]> = image.encode(rikka_image::Png).unwrap().into();
    let staged = Staged::new(&Subject {
        mode: Mode::Clay,
        ..Subject::new(Arc::new(board()))
    })
    .unwrap();
    let reference = Reference::new("Sheet", bytes, Quat::IDENTITY, None, staged.bounds()).unwrap();
    let shot = Shot::around(staged.bounds(), Quat::IDENTITY, SIZE);
    let mut picture = Picture {
        size: SIZE,
        rgba: vec![128; (SIZE.width * SIZE.height * 4) as usize],
    };
    let found = compare(&mut picture, &shot, staged.surfaces(), &reference, &image);
    assert!((found.overlap - 0.5).abs() < 0.03, "{}", found.overlap);
    let span = found.spans[7];
    let (model, wanted) = (span.model.unwrap(), span.reference.unwrap());
    assert!(
        (model[0] + 0.5).abs() < 0.01 && (wanted[1] - 0.25).abs() < 0.01,
        "{span:?}"
    );
    let step = rule(&mut picture, &shot, None).unwrap();
    assert!((step - 0.5).abs() < 1e-6 || step < 0.5);
}

#[test]
fn a_spot_names_the_nearest_part_and_its_place_at_rest() {
    let document = made(json!([
        { "op": "rig.bone", "bone": "hips", "at": [0, 0, 0] },
        { "op": "shape.box", "part": "body/near", "at": [0, 0, 2], "size": [1, 1, 1], "bind": "hips" },
        { "op": "shape.box", "part": "body/far", "at": [0, 0, 0], "size": [1, 1, 1], "bind": "hips" },
        { "op": "pose.set", "pose": "turned", "bones": { "hips": [0, 90, 0] } },
    ]));
    let pose = document.poses.values().next().unwrap().clone();
    let document = Arc::new(document);
    let still = Staged::new(&Subject {
        mode: Mode::Clay,
        ..Subject::new(Arc::clone(&document))
    })
    .unwrap();
    let ray = Ray::new(Vec3::new(0.1, 0.2, 9.0), Vec3::NEG_Z).unwrap();
    let seen = spot(&document, still.surfaces(), &ray).unwrap();
    assert_eq!(seen.part.to_string(), "body/near");
    assert!(
        seen.rest.distance(Vec3::new(0.1, 0.2, 2.5)) < 1e-4,
        "{seen:?}"
    );

    let turned = Staged::new(&Subject {
        mode: Mode::Clay,
        pose: Some(pose),
        ..Subject::new(Arc::clone(&document))
    })
    .unwrap();
    let ray = Ray::new(Vec3::new(9.0, 0.2, -0.1), Vec3::NEG_X).unwrap();
    let seen = spot(&document, turned.surfaces(), &ray).unwrap();
    assert_eq!(seen.part.to_string(), "body/near");
    assert!(
        seen.seen.distance(Vec3::new(2.5, 0.2, -0.1)) < 1e-3,
        "{seen:?}"
    );
    assert!(
        seen.rest.distance(Vec3::new(0.1, 0.2, 2.5)) < 1e-3,
        "{seen:?}"
    );
    let past = Ray::new(ray.origin(), Vec3::Y).unwrap();
    assert!(spot(&document, turned.surfaces(), &past).is_none());
}
