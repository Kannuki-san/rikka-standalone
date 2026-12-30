use std::sync::mpsc::{Receiver, channel};

use ade_model_tools::order;
use ade_model_view::{Extent, Studio};
use ade_model_workshop::{Activity, Work, Workshop};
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
                let renderer = rikka_test_renderer::renderer("ade-model-workshop")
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
fn a_figure_is_dressed_painted_checked_and_saved() {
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
    let refused = bench.call(
        "export",
        json!({ "path": bench.path("figure.vrm"), "material": "body#skin" }),
    );
    assert!(refused.unwrap_err().contains("psd"));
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
fn terms_are_set_and_told_for_the_model_and_for_clothes_of_others() {
    let bench = Bench::new();
    let path = bench.path("box.rk3d");
    let made = bench.told("new", json!({ "path": path, "name": "Box" }));
    assert!(made.contains("license unknown"), "{made}");
    let set = |rights: Value| {
        let mut step = json!({ "op": "outfit.set", "outfit": "stage" });
        step.as_object_mut()
            .unwrap()
            .extend(rights.as_object().unwrap().clone());
        bench.call("edit", json!({ "name": "Terms", "steps": [step] }))
    };
    let partial = set(json!({ "license": "Len's terms", "permissions": { "hate": false } }));
    let refused = partial.unwrap_err();
    assert!(refused.contains("needs worn_by, commercial"), "{refused}");
    let twofold = set(json!({ "license": "model", "permissions": { "hate": false } }));
    let refused = twofold.unwrap_err();
    assert!(refused.contains("leave out `permissions`"), "{refused}");
    bench.told(
        "edit",
        json!({ "name": "Terms", "steps": [
            { "op": "model.set", "authors": ["Rin"], "license": "CC BY 4.0" },
            shape("body/box", 0.0),
            shape("stage/cape", 2.0),
            { "op": "outfit.set", "outfit": "stage", "authors": ["Len"], "license": "Len's terms",
              "permissions": { "worn_by": "everyone", "commercial": "individuals",
                "credit": "required", "changes": "private", "redistribution": false,
                "violence": true, "sexual_content": false, "politics_and_religion": false,
                "hate": false } },
            { "op": "part.set", "part": "stage/cape", "own_view": "hidden" },
        ] }),
    );
    let told = bench.told("model", json!({}));
    assert!(
        told.contains("by Rin, CC BY 4.0: worn by everyone, commercial use,"),
        "{told}"
    );
    assert!(
        told.contains("by Len, Len's terms: worn by everyone, commercial use by individuals"),
        "{told}"
    );
    let cape = bench.told("model", json!({ "part": "stage/cape" }));
    assert!(cape.contains("own eyes do not see it"), "{cape}");
    for step in [
        json!({ "op": "part.copy", "part": "stage/cape", "to": "home/cape" }),
        json!({ "op": "mesh.join", "part": "body/box", "with": ["stage/cape"] }),
    ] {
        let moved = bench.told("edit", json!({ "name": "Move", "steps": [step] }));
        assert!(
            moved.contains("still falls under the license of stage"),
            "{moved}"
        );
    }
}

#[test]
fn what_is_left_of_a_damaged_file_opens_beside_its_history() {
    let bench = Bench::new();
    let path = bench.path("box.rk3d");
    bench.told("new", json!({ "path": path, "name": "Box" }));
    let steps = json!([shape("body/box", 0.0), shape("body/lid", 2.0)]);
    bench.told("edit", json!({ "name": "Boxes", "steps": steps }));

    let mut bytes = std::fs::read(&path).unwrap();
    let entry = b"body/parts/lid/mesh/positions.bin";
    let at = bytes.windows(entry.len()).position(|held| held == entry);
    bytes[at.unwrap() + entry.len() + 2] ^= 0xff;
    std::fs::write(&path, &bytes).unwrap();
    let refused = bench.call("open", json!({ "path": path })).unwrap_err();
    assert!(refused.contains("`salvage`"), "{refused}");

    let opened = bench.told("open", json!({ "path": path, "salvage": true }));
    assert!(opened.contains("What was lost"), "{opened}");
    assert!(opened.contains("Earlier entries"), "{opened}");
    let copy = bench.path("saved.rk3d");
    bench.told("save", json!({ "path": copy }));
    let parts = |path: &str| -> Vec<String> {
        let file = bench.file(path);
        file.parts().map(|(place, _)| place.to_string()).collect()
    };
    assert_eq!(parts(&copy), ["body/box"]);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    bench.told("history", json!({ "action": "undo" }));
    assert_eq!(parts(&copy), ["body/box", "body/lid"]);
}

#[test]
fn what_someone_else_wrote_is_taken_up_and_the_agent_hears_of_it_once() {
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
    assert!(told.contains("outside this workshop"), "{told}");
    let file = bench.file(&path);
    assert_eq!(file.info.name, "Theirs");
    assert_eq!(file.parts().count(), 1);
    let told = edit("Another", 3.0);
    assert!(!told.contains("outside this workshop"), "{told}");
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

/// The color in the middle of the picture a material shows.
fn middle(bench: &Bench, path: &str) -> [u8; 4] {
    let document = bench.file(path);
    let material = &document.body.materials.materials["cloth"];
    let texture = &material.textures[&rikka_rk3d::TextureSlot::BaseColor];
    let image = document
        .image(
            &texture
                .image
                .resolved(&rikka_rk3d::Scope::Owner(rikka_rk3d::Owner::Body)),
        )
        .expect("the picture is held");
    let decoded = rikka_image::read(&image.bytes[..])
        .decode()
        .expect("it opens");
    let (width, height) = decoded.dimensions();
    let at = ((height / 2 * width + width / 2) * 4) as usize;
    let rgba = decoded.into_rgba8();
    [0, 1, 2, 3].map(|channel| rgba[at + channel])
}

fn psd(path: &str, color: [u8; 3]) {
    use rikka_psd::{ChannelId, ColorMode, Compression, Depth, Layer, Node, Plane, Rect};
    let side = 64;
    let layer = |name: &str, [red, green, blue]: [u8; 3]| {
        let plane = |value: u8| {
            let samples = vec![value; side as usize * side as usize];
            Plane::from_bytes(side, side, Depth::Eight, &samples).unwrap()
        };
        let mut layer = Layer::new(name);
        let planes = [
            (ChannelId::Color(0), plane(red)),
            (ChannelId::Color(1), plane(green)),
            (ChannelId::Color(2), plane(blue)),
            (ChannelId::Transparency, plane(255)),
        ];
        layer
            .set_pixels(Rect::from_size(0, 0, side, side), &planes, Compression::Rle)
            .unwrap();
        Node::Layer(layer)
    };
    let mut document = rikka_psd::Document::new(side, side, Depth::Eight, ColorMode::Rgb);
    document.layers = vec![layer("Painting", color), layer("UV map", [0, 255, 160])];
    std::fs::write(path, document.to_bytes().unwrap()).unwrap();
}

#[test]
fn a_model_follows_the_layered_file_its_picture_is_painted_in() {
    let bench = Bench::new();
    let path = bench.path("sheet.rk3d");
    bench.told("new", json!({ "path": path, "name": "Sheet" }));
    let file = bench.path("cloth.psd");
    psd(&file, [200, 30, 20]);
    let program =
        "float4 paint(Place p) { return float4(0.0, 0.0, 1.0, p.at.y > k.top ? 1.0 : 0.0); }";
    bench.told(
        "edit",
        json!({ "name": "Cloth", "steps": [
            { "op": "shape.tube", "part": "body/cloth", "material": "cloth",
              "path": [[0, 0, 0], [0, 1, 0]], "width": 0.5, "sides": 12, "rows": 4 },
            { "op": "image.add", "image": "cloth", "path": file },
            { "op": "paint.layer", "material": "cloth", "layer": "painted",
              "content": { "kind": "image", "image": "body#cloth" } },
            { "op": "paint.layer", "material": "cloth", "layer": "above",
              "content": { "kind": "shader", "code": program, "params": { "top": 2 } } },
        ] }),
    );
    assert_eq!(middle(&bench, &path), [200, 30, 20, 255]);

    psd(&file, [20, 160, 40]);
    bench.workshop.refresher()();
    let told = bench.told("model", json!({ "list": "materials" }));
    assert!(told.contains("cloth.psd changed"), "{told}");
    assert!(told.contains("k.top"), "the program is told: {told}");
    assert_eq!(middle(&bench, &path), [20, 160, 40, 255]);
    let told = bench.told("history", json!({ "action": "undo" }));
    assert!(!told.contains("cloth.psd changed"), "{told}");
    assert_eq!(middle(&bench, &path), [200, 30, 20, 255]);

    let template = bench.path("template.psd");
    bench.told(
        "export",
        json!({ "path": template, "material": "body#cloth" }),
    );
    let held = rikka_psd::Document::read(&std::fs::read(&template).unwrap()).unwrap();
    let names: Vec<&str> = held.layers.iter().map(rikka_psd::Node::name).collect();
    assert_eq!(names, ["Painting", "UV map"]);
    let template = std::path::Path::new(&template);
    let picture = rikka_psd_flatten::flatten_without(template, "UV map").unwrap();
    let pixels = picture.pixels.as_chunks::<4>().0;
    assert!(pixels.iter().all(|pixel| pixel[1] < 128), "no edges on it");
}

#[test]
fn the_programs_of_the_guide_run() {
    let guide = include_str!("../../../prompts/modeler/guides/shaders.md");
    let programs = guide
        .split('`')
        .filter(|part| part.starts_with("float4 paint(Place p) {"));
    let mut count = 0;
    for program in programs {
        let params = vec![("grain".to_owned(), 0.0015)];
        rikka_pixel_shader::compile_cover(program, &params).expect("it compiles");
        count += 1;
    }
    assert_eq!(count, 1);
}

#[test]
fn clothes_are_worn_undone_and_taken_off() {
    let bench = Bench::new();
    let path = bench.path("figure.rk3d");
    bench.told(
        "new",
        json!({ "path": path, "name": "Rin", "body": "female" }),
    );
    bench.told(
        "edit",
        json!({ "name": "Skirt", "steps": [
            { "op": "shape.loft", "part": "casual/skirt", "slot": "bottom", "rows": 12, "sections": [
                { "at": [0.0, 1.0, 0.0], "width": 0.3, "depth": 0.24 },
                { "at": [0.0, 0.65, 0.0], "width": 0.6, "depth": 0.5 },
            ] },
            { "op": "fit.clear", "part": "casual/skirt" },
            { "op": "cloth.set", "part": "casual/skirt", "fabric": "cotton" },
            { "op": "cloth.hold", "part": "casual/skirt", "hold": "waist",
              "where": { "box": [[-1, 0.96, -1], [1, 1.1, 1]] } },
            { "op": "cloth.opening", "part": "casual/skirt", "opening": "side",
              "cut": [[0.15, 1.0, 0.0], [0.24, 0.8, 0.0]] },
            { "op": "cloth.fastener", "part": "casual/skirt", "fastener": "zip", "kind": "zipper",
              "opening": "side" },
            { "op": "outfit.set", "outfit": "casual", "default": true },
        ] }),
    );
    let worn = bench
        .call(
            "wear",
            json!({ "act": "raise-arms", "undo": ["casual/skirt#zip"],
                    "take_off": ["casual/skirt"], "frames": 2, "width": 512, "quality": "low" }),
        )
        .unwrap();
    assert_eq!(worn.images().len(), 1);
    let told = worn.text();
    assert!(told.contains("At worst during raise-arms"), "{told}");
    assert!(told.contains("casual/skirt#zip bears"), "{told}");
    assert!(told.contains("casual/skirt came off"), "{told}");
    let refused = bench
        .call(
            "wear",
            json!({ "undo": ["casual/skirt#button"], "frames": 0 }),
        )
        .unwrap_err();
    assert!(refused.contains("casual/skirt#button"), "{refused}");
}
