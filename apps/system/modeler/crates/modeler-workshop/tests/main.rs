use std::sync::mpsc::{Receiver, channel};

use modeler_assistant::order;
use modeler_view::{Extent, Studio};
use modeler_workshop::{Activity, Work, Workshop};
use rikka_rk3d::Document;
use rikka_tool::Reply;
use serde_json::{Value, json};

struct Bench {
    workshop: Workshop,
    seen: Receiver<Activity>,
    folder: tempfile::TempDir,
}

impl Bench {
    fn new() -> Bench {
        let folder = tempfile::tempdir().unwrap();
        let (told, seen) = channel();
        let workshop = Workshop::with_studio(
            folder.path().join("history"),
            move |activity| told.send(activity).unwrap(),
            || {
                let renderer = rikka_test_renderer::fluid_renderer("modeler-workshop")
                    .map_err(|error| error.to_string())?;
                let (lock, renderer) = renderer.split();
                std::mem::forget(lock);
                Studio::with_renderer(renderer)
            },
        );
        Bench {
            workshop: workshop.unwrap(),
            seen,
            folder,
        }
    }

    fn path(&self, name: &str) -> String {
        self.folder.path().join(name).to_string_lossy().into_owned()
    }

    fn call(&self, tool: &str, input: Value) -> Result<Reply, String> {
        let (answer, answered) = channel();
        let order = order(tool, input)?;
        self.workshop
            .order(order, move |reply| answer.send(reply).unwrap());
        answered.recv().unwrap()
    }

    fn told(&self, tool: &str, input: Value) -> String {
        let reply = self
            .call(tool, input)
            .unwrap_or_else(|error| panic!("{tool}: {error}"));
        reply.text().to_owned()
    }
}

impl Bench {
    fn seen(&self) -> Vec<Activity> {
        self.seen.try_iter().collect()
    }

    fn file(&self, path: &str) -> Document {
        Document::load(path).unwrap().document
    }
}

#[test]
fn a_figure_is_dressed_painted_checked_saved_and_exported() {
    let bench = Bench::new();
    let path = bench.path("figure.rk3d");
    let made = bench.told(
        "new",
        json!({ "path": path, "name": "Rin", "body": "female" }),
    );
    assert!(
        made.contains("body/skin") && made.contains("saved"),
        "{made}"
    );
    assert_eq!(bench.file(&path).info.name, "Rin");

    let measured = bench.told(
        "measure",
        json!({ "part": "body/skin", "where": ["chest", "waist"], "sections": { "axis": "y", "at": [1.13] } }),
    );
    assert_eq!(measured.matches("around]").count(), 1, "{measured}");

    let edited = bench
        .call(
            "edit",
            json!({
                "name": "Shirt",
                "steps": [
                    { "op": "shape.cover", "part": "casual/shirt", "from": "body/skin", "slot": "top",
                      "where": ["chest", "waist", "shoulders", "upper-arms"], "gap": 0.006, "even": 3,
                      "material": "shirt" },
                    { "op": "fit.clear", "part": "casual/shirt" },
                    { "op": "fit.hide", "part": "casual/shirt" },
                    { "op": "uv.unwrap", "part": "casual/shirt" },
                    { "op": "paint.layer", "material": "casual#shirt", "layer": "ground",
                      "content": { "kind": "color", "color": "#3366cc" } },
                    { "op": "outfit.set", "outfit": "casual", "default": true },
                ],
                "view": { "width": 512 },
            }),
        )
        .unwrap();
    assert_eq!(edited.images().len(), 1);
    assert!(
        edited.text().contains("+ casual/shirt"),
        "{}",
        edited.text()
    );
    assert!(!edited.text().contains("New problems"), "{}", edited.text());

    let sunk = bench.told(
        "edit",
        json!({ "name": "Shrink", "steps": [
            { "op": "mesh.move", "part": "casual/shirt", "raise": -0.02 },
        ] }),
    );
    assert!(
        sunk.contains("New problems") && sunk.contains("sinks in"),
        "{sunk}"
    );
    assert!(
        bench
            .told("history", json!({ "action": "undo" }))
            .contains("Shirt")
    );
    let list = bench.told("history", json!({ "action": "list" }));
    assert!(list.contains("← here") && list.contains("Shrink"), "{list}");
    bench.told("history", json!({ "action": "redo" }));
    let kept = bench.told(
        "history",
        json!({ "action": "restore", "index": 1, "part": "casual/shirt" }),
    );
    assert!(kept.contains("points moved up to 20.0 mm"), "{kept}");

    let copied = bench.told(
        "edit",
        json!({ "name": "Spare", "steps": [
            { "op": "part.copy", "part": "casual/shirt", "to": "spare/shirt" },
            { "op": "part.set", "part": "casual/shirt", "name": "Shirt" },
        ] }),
    );
    assert!(
        copied.contains("+ spare/shirt") && copied.contains("casual/parts/shirt"),
        "{copied}"
    );
    let dressed = bench.file(&path);
    let pose = dressed.poses.keys().next_back().unwrap();
    let place = |pose: Option<&str>| {
        bench.told(
            "measure",
            json!({ "part": "spare/shirt", "to": "body/skin", "pose": pose }),
        )
    };
    assert_ne!(place(None), place(Some(pose.as_str())));
    let refused = bench.call(
        "measure",
        json!({ "part": "spare/shirt", "to": "casual/shirt", "pose": pose.as_str() }),
    );
    assert!(refused.unwrap_err().contains("does not wear"));

    bench.told("save", json!({}));
    for name in [
        "figure.vrm",
        "figure.pmx",
        "figure.glb",
        "figure.fbx",
        "figure.unitypackage",
    ] {
        let path = bench.path(name);
        let wrote = bench.told("export", json!({ "path": path }));
        assert!(wrote.starts_with("Wrote"), "{wrote}");
        assert!(std::fs::metadata(&path).unwrap().len() > 100_000, "{name}");
    }
    let refused = bench.call("export", json!({ "path": bench.path("figure.xyz") }));
    assert!(refused.unwrap_err().contains("vrm"));
}

#[test]
fn a_picture_is_hung_compared_and_projected() {
    let bench = Bench::new();
    let mut pixels = vec![0u8; 200 * 200 * 4];
    for y in 50..150 {
        for x in 50..150 {
            pixels[(y * 200 + x) * 4..][..4].copy_from_slice(&[200, 40, 40, 255]);
        }
    }
    let image = rikka_image::Image::from_rgba8(200, 200, pixels).unwrap();
    let picture = bench.path("front.png");
    std::fs::write(&picture, image.encode(rikka_image::Png).unwrap()).unwrap();
    bench.told(
        "new",
        json!({ "path": bench.path("box.rk3d"), "name": "Box" }),
    );
    bench.told(
        "edit",
        json!({ "name": "Box", "steps": [
            { "op": "shape.box", "part": "body/box", "at": [0, 0.5, 0], "size": [1, 1, 1] },
            { "op": "uv.unwrap", "part": "body/box" },
        ] }),
    );
    let hung = bench.told(
        "reference",
        json!({ "reference": "front", "path": picture }),
    );
    assert!(hung.contains("2.000 × 2.000 m"), "{hung}");
    let compared = bench
        .call("view", json!({ "reference": "front", "compare": true }))
        .unwrap();
    assert!(
        compared.text().contains("Outlines agree on 9") || compared.text().contains("100 %"),
        "{}",
        compared.text()
    );
    bench.told(
        "edit",
        json!({ "name": "Print", "steps": [
            { "op": "paint.layer", "material": "box", "layer": "print",
              "content": { "kind": "projection", "reference": "front" } },
        ] }),
    );
    let layout = bench.call("view", json!({ "uv": "box" })).unwrap();
    assert_eq!(layout.images().len(), 1);
    let refused = bench
        .call("view", json!({ "reference": "side" }))
        .unwrap_err();
    assert!(refused.contains("front"), "{refused}");
}

fn shape(part: &str, at: f32) -> Value {
    json!({ "op": "shape.box", "part": part, "at": [at, 0, 0], "size": [1, 1, 1] })
}

#[test]
fn every_change_is_in_the_file_at_once_and_can_be_undone_after_closing() {
    let bench = Bench::new();
    let path = bench.path("box.rk3d");
    bench.told("new", json!({ "path": path, "name": "Box" }));
    bench.told(
        "edit",
        json!({ "name": "Box", "steps": [shape("body/box", 0.0)] }),
    );
    assert_eq!(bench.file(&path).parts().count(), 1);
    bench.told("history", json!({ "action": "undo" }));
    assert_eq!(bench.file(&path).parts().count(), 0);
    bench.told("history", json!({ "action": "redo" }));
    assert_eq!(bench.file(&path).parts().count(), 1);

    drop(bench.workshop);
    let again = Workshop::with_studio(
        bench.folder.path().join("history"),
        |_| {},
        || Err("no GPU here".to_owned()),
    );
    let bench = Bench {
        workshop: again.unwrap(),
        ..bench
    };
    let opened = bench.told("open", json!({ "path": path }));
    assert!(opened.contains("entry 1 of 1"), "{opened}");
    bench.told("history", json!({ "action": "undo" }));
    assert!(!bench.told("model", json!({})).contains("body/box"));
    let refused = bench.call("view", json!({})).unwrap_err();
    assert!(refused.contains("no GPU here"), "{refused}");
}

#[test]
fn a_file_someone_else_wrote_is_left_alone_and_the_agent_hears_of_it() {
    let bench = Bench::new();
    let path = bench.path("box.rk3d");
    bench.told("new", json!({ "path": path, "name": "Box" }));
    let mut other = bench.file(&path);
    other.info.name = "Theirs".to_owned();
    other.save(&path, rikka_rk3d::Overwrite::Anything).unwrap();
    let edit = |name: &str, at: f32| {
        let steps = json!([shape("body/box", at)]);
        bench.told("edit", json!({ "name": name, "steps": steps }))
    };
    let told = edit("Box", 0.0);
    assert!(told.contains("does not hold this yet"), "{told}");
    let seen = bench.seen();
    let is_told = seen
        .iter()
        .any(|activity| matches!(activity, Activity::Unwritten(_)));
    assert!(is_told, "whoever watches hears of it too");
    assert_eq!(bench.file(&path).info.name, "Theirs");
    bench.told("save", json!({ "anyway": true }));
    assert_eq!(bench.file(&path).parts().count(), 1);
    let told = edit("Another", 3.0);
    assert!(!told.contains("does not hold"), "{told}");
}

#[test]
fn whoever_watches_sees_what_the_agent_does_and_where() {
    let bench = Bench::new();
    bench.told(
        "new",
        json!({ "path": bench.path("two.rk3d"), "name": "Two" }),
    );
    let boxes = json!([shape("body/left", 2.0), shape("body/right", -2.0)]);
    bench.told("edit", json!({ "name": "Boxes", "steps": boxes }));
    bench.seen();
    let push = json!([
        { "op": "mesh.move", "part": "body/right", "by": [0, 0, 1],
          "where": { "facing": [0, 0, 1] } },
    ]);
    bench.told("edit", json!({ "name": "Push", "steps": push }));
    let seen = bench.seen();
    assert!(matches!(&seen[0], Activity::Begins(Work::Editing(name)) if name == "Push"));
    assert!(matches!(
        seen.last(),
        Some(Activity::Ends { is_refused: false })
    ));
    let regard = seen.iter().find_map(|activity| match activity {
        Activity::Stands { changed, .. } => changed.as_ref(),
        _ => None,
    });
    let regard = regard.expect("a change is told");
    let parts: Vec<_> = regard.parts.iter().collect();
    let [(part, Extent::Points(points))] = &parts[..] else {
        panic!("{parts:?}");
    };
    assert_eq!((part.to_string().as_str(), points.len()), ("body/right", 4));
    assert!(
        (regard.bounds.min.z - 1.5).abs() < 1e-4,
        "{:?}",
        regard.bounds
    );

    let view = json!({ "from": "back", "mode": "clay" });
    bench.told("view", view);
    let looks = bench
        .seen()
        .into_iter()
        .find_map(|activity| match activity {
            Activity::Looks(look) => Some(look),
            _ => None,
        });
    let look = looks.expect("a look is told");
    assert_eq!((look.shots.len(), look.act), (1, None));

    bench
        .call("measure", json!({ "part": "body/none" }))
        .unwrap_err();
    assert!(matches!(
        bench.seen().last(),
        Some(Activity::Ends { is_refused: true })
    ));
}

#[test]
fn a_moving_figure_is_seen_moment_by_moment() {
    let bench = Bench::new();
    bench.told(
        "new",
        json!({ "path": bench.path("walker.rk3d"), "name": "Walker", "body": "female" }),
    );
    let reply = bench
        .call(
            "view",
            json!({ "moving": "walk", "frames": 6, "from": "left", "mode": "clay" }),
        )
        .unwrap();
    assert_eq!(reply.images().len(), 1);
    assert!(
        reply.text().contains("6 moments from left"),
        "{}",
        reply.text()
    );
    for refused in [
        json!({ "moving": "walk", "pose": "t-pose" }),
        json!({ "moving": "walk", "frames": 99 }),
        json!({ "moving": "walk", "from": ["left", "right"] }),
        json!({ "moving": "fly" }),
    ] {
        bench.call("view", refused).unwrap_err();
    }
}

#[test]
fn only_some_parts_of_a_moving_figure_can_be_seen_in_every_mode() {
    let bench = Bench::new();
    bench.told(
        "new",
        json!({ "path": bench.path("walker.rk3d"), "name": "Walker", "body": "female" }),
    );
    for mode in ["shaded", "clay"] {
        let view = json!({ "moving": "jump", "frames": 4, "mode": mode, "parts": ["body/face"] });
        let reply = bench.call("view", view).unwrap();
        let high = reply.text().split_once(" m high").unwrap().0;
        let high: f32 = high.rsplit(' ').next().unwrap().parse().unwrap();
        assert!((0.3..1.2).contains(&high), "{mode}: {}", reply.text());
    }
}
