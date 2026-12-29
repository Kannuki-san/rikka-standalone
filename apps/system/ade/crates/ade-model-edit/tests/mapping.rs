use std::collections::BTreeSet;

use glam::Vec2;
use rikka_rk3d::Document;
use serde_json::{Value, json};

use crate::support::{done, empty, part, tried};

fn tube(more: Value) -> Document {
    let mut steps = json!([
        { "op": "shape.tube", "part": "body/sleeve", "slot": "top", "bind": "none",
          "path": [[0, 0, 0], [0, 1, 0]], "width": 0.3, "sides": 12, "rows": 6 },
        { "op": "uv.unwrap", "part": "body/sleeve", "angle": 40 },
    ]);
    let steps_list = steps.as_array_mut().unwrap();
    steps_list.extend(more.as_array().unwrap().iter().cloned());
    done(&empty(), steps).document
}

fn uvs(document: &Document) -> Vec<Vec2> {
    let maps = &part(document, "body/sleeve").mesh.uv_maps;
    maps.first().unwrap().values.to_vec()
}

fn area(document: &Document) -> f32 {
    let uvs = uvs(document);
    let mesh = &part(document, "body/sleeve").mesh;
    let triangles = mesh.triangles().corners;
    triangles
        .iter()
        .map(|corners| {
            let [a, b, c] = corners.map(|corner| uvs[corner as usize]);
            (b - a).perp_dot(c - a).abs() * 0.5
        })
        .sum()
}

#[test]
fn stitching_takes_the_seam_out_and_brings_both_sides_together() {
    let seam = json!([
        { "op": "uv.seam", "part": "body/sleeve", "around": [0.15, 0.5, 0], "along": [0, 0, 1] },
        { "op": "uv.unwrap", "part": "body/sleeve", "seams_only": true },
    ]);
    let cut = json!([
        { "op": "uv.seam", "part": "body/sleeve", "path": [[0, 0, 0.15], [0, 1, 0.15]] },
        seam[0], seam[1],
    ]);
    let told = |document: &Document| {
        let pack = json!([{ "op": "uv.pack", "part": "body/sleeve" }]);
        done(document, pack).notes.join(" ")
    };
    let parted = tube(cut);
    assert!(told(&parted).contains("2 charts"), "{}", told(&parted));
    let joined = done(
        &parted,
        json!([{ "op": "uv.stitch", "part": "body/sleeve", "around": [0.15, 0.5, 0], "along": [0, 0, 1] }]),
    );
    assert!(
        told(&joined.document).contains("1 charts"),
        "{}",
        told(&joined.document)
    );
}

#[test]
fn packing_fills_the_square_and_stays_inside_it() {
    let small = {
        let mut document = tube(json!([]));
        let place = "body/sleeve".parse().unwrap();
        let mesh = &mut document.part_mut(&place).unwrap().mesh;
        for uv in mesh.uv_maps[0].values.edit().iter_mut() {
            *uv *= 0.2;
        }
        document
    };
    let packed = done(&small, json!([{ "op": "uv.pack", "part": "body/sleeve" }])).document;
    assert!(area(&packed) > area(&small) * 4.0);
    let inside = |uv: &Vec2| (-1e-4..=1.0001).contains(&uv.x) && (-1e-4..=1.0001).contains(&uv.y);
    assert!(uvs(&packed).iter().all(inside));
}

#[test]
fn straightened_quads_lie_in_rows_and_columns() {
    let document = tube(json!([
        { "op": "uv.seam", "part": "body/sleeve", "path": [[0, 0, 0.15], [0, 1, 0.15]] },
        { "op": "uv.unwrap", "part": "body/sleeve", "seams_only": true },
        { "op": "uv.straighten", "part": "body/sleeve" },
    ]));
    let tenth = |value: f32| (value * 2000.0).round() as i32;
    let lines = |axis: usize| -> usize {
        let lines: BTreeSet<i32> = uvs(&document).iter().map(|uv| tenth(uv[axis])).collect();
        lines.len()
    };
    assert!(lines(0).min(lines(1)) <= 8, "{} by {}", lines(0), lines(1));
}

#[test]
fn relaxing_moves_only_what_is_chosen() {
    let before = tube(json!([]));
    let after = done(
        &before,
        json!([{ "op": "uv.relax", "part": "body/sleeve", "rounds": 5,
                 "where": { "box": [[-1, 0.7, -1], [1, 1, 1]] } }]),
    )
    .document;
    let mesh = &part(&before, "body/sleeve").mesh;
    for (corner, (was, is)) in uvs(&before).iter().zip(uvs(&after)).enumerate() {
        let height = mesh.positions[mesh.corners[corner] as usize].y;
        assert!(
            height > 0.6 || was.distance(is) < 1e-6,
            "{height}: {was} to {is}"
        );
    }
}

#[test]
fn a_map_that_is_not_there_is_made_first() {
    let bare = json!([
        { "op": "shape.mesh", "part": "body/leaf", "points": [[0, 0, 0], [1, 0, 0], [0, 1, 0]],
          "faces": [[0, 1, 2]] },
        { "op": "uv.pack", "part": "body/leaf", "uv": "second" },
    ]);
    let refused = tried(&empty(), bare).unwrap_err();
    assert!(refused.reason.contains("uv.unwrap"), "{}", refused.reason);
}
