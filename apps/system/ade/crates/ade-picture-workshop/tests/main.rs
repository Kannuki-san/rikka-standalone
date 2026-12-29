use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use ade_picture_tools::order;
use ade_picture_workshop::{Activity, Work, Workshop};
use rikka_image_edit::Imaging;
use rikka_paint_document::{Document, Edit, Layer, Saving};
use serde_json::{Value, json};
use tempfile::TempDir;

struct Bench {
    workshop: Workshop,
    seen: Receiver<Activity>,
    folder: TempDir,
}

impl Bench {
    fn new() -> Bench {
        let folder = tempfile::tempdir().expect("a folder");
        let (tell, seen) = channel();
        let workshop = Workshop::open(
            folder.path().join("works"),
            move |activity| {
                let _ = tell.send(activity);
            },
            || Imaging::headless().map_err(|error| error.to_string()),
        )
        .expect("a workshop");
        Bench {
            workshop,
            seen,
            folder,
        }
    }

    fn call(&self, tool: &str, input: Value) -> Result<String, String> {
        let order = order(tool, input).expect("the call reads");
        let (answer, answered) = channel();
        self.workshop.order(order, move |reply| {
            let _ = answer.send(reply.map(|reply| reply.text().to_owned()));
        });
        answered.recv().expect("the workshop answers")
    }

    fn done(&self, tool: &str, input: Value) -> String {
        self.call(tool, input)
            .unwrap_or_else(|refusal| panic!("{tool} was refused: {refusal}"))
    }

    fn begin(&self, name: &str) {
        self.done(
            "new",
            json!({ "name": name, "width": 64, "height": 48, "background": "#ffffff" }),
        );
    }

    fn work(&self, name: &str) -> PathBuf {
        self.folder.path().join("works").join(name)
    }
}

fn square(layer: &str, color: &str) -> Value {
    json!([
        { "op": "layer.new", "name": layer },
        { "op": "draw.rectangle", "rect": [8, 8, 16, 16], "fill": color },
    ])
}

fn names(path: &Path) -> Vec<String> {
    let imaging = Imaging::headless().expect("a GPU");
    let document = Document::open(path, &imaging).expect("the working file opens");
    let layers: Vec<Layer> = document.layers();
    layers.into_iter().map(|layer| layer.name).collect()
}

#[test]
fn every_change_is_in_the_working_file() {
    let bench = Bench::new();
    bench.begin("hero");
    let told = bench.done(
        "edit",
        json!({ "name": "Red square", "steps": square("square", "#ff0000") }),
    );
    assert!(told.contains("changed within [8, 8, 16, 16]"), "{told}");
    let file = bench.work("hero.psd");
    drop(bench.workshop);
    assert_eq!(names(&file)[0], "square");
}

#[test]
fn an_opened_file_is_never_written_to() {
    let bench = Bench::new();
    bench.begin("photo");
    let given = bench.folder.path().join("given.psd");
    std::fs::copy(bench.work("photo.psd"), &given).expect("a given file");
    let before = std::fs::read(&given).expect("its bytes");

    bench.done("open", json!({ "path": given }));
    bench.done(
        "edit",
        json!({ "name": "Square", "steps": square("square", "#00ff00") }),
    );

    assert_eq!(std::fs::read(&given).expect("its bytes"), before);
    assert!(bench.work("given.psd").is_file());
}

#[test]
fn a_failing_step_leaves_everything_as_it_was() {
    let bench = Bench::new();
    bench.begin("hero");
    let refusal = bench
        .call(
            "edit",
            json!({ "name": "Broken", "steps": [
                { "op": "layer.new", "name": "kept?" },
                { "op": "layer.delete", "layer": "nowhere" },
            ] }),
        )
        .expect_err("the second step fails");
    assert!(refusal.contains("step 2"), "{refusal}");
    assert!(!bench.done("document", json!({})).contains("kept?"));
}

#[test]
fn drawing_that_cannot_be_seen_is_told() {
    let bench = Bench::new();
    bench.begin("hero");
    bench.done(
        "edit",
        json!({ "name": "Cover", "steps": [
            { "op": "layer.new", "name": "cover" },
            { "op": "draw.fill", "color": "#202020" },
        ] }),
    );
    let told = bench.done(
        "edit",
        json!({ "name": "Below", "steps": [
            { "op": "draw.rectangle", "layer": "Background", "rect": [2, 2, 9, 9], "fill": "#ff0000" },
        ] }),
    );
    assert!(
        told.contains("No pixel of the picture looks different"),
        "{told}"
    );
}

#[test]
fn a_file_changed_elsewhere_is_read_again() {
    let bench = Bench::new();
    bench.begin("hero");
    let file = bench.work("hero.psd");
    let imaging = Imaging::headless().expect("a GPU");
    let mut elsewhere = Document::open(&file, &imaging).expect("the working file opens");
    let above = elsewhere.layers()[0].id;
    elsewhere
        .apply(&Edit::NewLayer {
            above,
            name: "by hand".to_owned(),
        })
        .expect("a layer");
    elsewhere.save(&file, &Saving::new()).expect("it is saved");

    let told = bench.done("document", json!({}));
    assert!(told.contains("outside this workshop"), "{told}");
    assert!(told.contains("by hand"), "{told}");
}

#[test]
fn saving_replaces_a_file_only_when_told_to() {
    let bench = Bench::new();
    bench.begin("hero");
    let home = tempfile::tempdir_in(std::env::home_dir().expect("a home")).expect("a folder");
    let path = home.path().join("hero.png");
    bench.done("save", json!({ "path": path }));
    let refusal = bench
        .call("save", json!({ "path": path }))
        .expect_err("a file is there");
    assert!(refusal.contains("overwrite"), "{refusal}");
    bench.done("save", json!({ "path": path, "overwrite": true }));
}

#[test]
fn the_watcher_sees_work_begin_the_picture_change_and_work_end() {
    let bench = Bench::new();
    bench.begin("hero");
    let _ = bench.seen.try_iter().count();
    bench.done(
        "edit",
        json!({ "name": "Square", "steps": square("square", "#ff0000") }),
    );
    let seen: Vec<Activity> = bench.seen.try_iter().collect();
    assert!(matches!(&seen[0], Activity::Begins(Work::Editing(name)) if name == "Square"));
    assert!(seen.iter().any(|activity| matches!(
        activity,
        Activity::Stands(shown) if shown.changed.is_some_and(|area| area.left == 8)
    )));
}

#[test]
fn layers_are_sorted_into_groups_and_put_out_alone() {
    let bench = Bench::new();
    bench.begin("figure");
    bench.done(
        "edit",
        json!({ "name": "Parts", "steps": [
            { "op": "layer.new", "name": "face" },
            { "op": "draw.ellipse", "rect": [8, 8, 32, 32], "fill": "#ffd0b0" },
            { "op": "layer.new", "name": "shade" },
            { "op": "draw.rectangle", "rect": [0, 24, 64, 24], "fill": "#d08070" },
            { "op": "layer.clip" },
            { "op": "layer.group", "layers": ["face", "shade"], "name": "head" },
        ] }),
    );
    let told = bench.done("document", json!({}));
    assert!(told.contains("\"head\" group"), "{told}");
    assert!(told.contains("\"shade\" pixel, clipped"), "{told}");

    let home = tempfile::tempdir_in(std::env::home_dir().expect("a home")).expect("a folder");
    let path = home.path().join("head.png");
    bench.done("save", json!({ "layer": "head", "path": path }));
    let imaging = Imaging::headless().expect("a GPU");
    let head = imaging.open(path.as_path()).expect("the part opens");
    let pixels = head.to_rgba8().expect("its pixels");
    let at = |x: usize, y: usize| &pixels[(y * 64 + x) * 4..][..4];
    assert_eq!(at(24, 16), [0xff, 0xd0, 0xb0, 0xff]);
    assert_eq!(at(24, 32), [0xd0, 0x80, 0x70, 0xff]);
    assert_eq!(at(60, 40)[3], 0, "nothing shows beside the face");
}

#[test]
fn a_program_paints_in_the_shape_of_its_layer_and_its_code_is_kept() {
    let bench = Bench::new();
    bench.begin("ball");
    let code = "float4 paint(Pixel p) { return float4(rgb(0x2040ffu) * k.strength, p.layer.a); }";
    let told = bench.done(
        "edit",
        json!({ "name": "Blue ball", "steps": [
            { "op": "layer.new", "name": "ball" },
            { "op": "draw.ellipse", "rect": [8, 8, 32, 32], "fill": "#ffffff" },
            { "op": "object.rasterize" },
            { "op": "draw.shader", "code": code, "params": { "strength": 1.0 } },
        ] }),
    );
    assert!(told.contains("changed within [8, 8, 32, 32]"), "{told}");
    let kept = bench.work("shaders/Blue-ball.slang");
    assert_eq!(std::fs::read_to_string(&kept).expect("the code"), code);
    let measured = bench.done("measure", json!({ "points": [[24, 24]] }));
    assert!(measured.contains("#2040ff"), "{measured}");

    bench.done(
        "edit",
        json!({ "name": "Darker", "steps": [
            { "op": "draw.shader", "file": kept, "params": { "strength": 0.5 } },
        ] }),
    );
    let measured = bench.done("measure", json!({ "points": [[24, 24]] }));
    assert!(measured.contains("#102080"), "{measured}");
}

#[test]
fn a_material_is_written_with_its_maps_and_tells_about_seams() {
    let bench = Bench::new();
    let tiled = "Surface surface(Pixel p) { Surface s = {}; float n = fbm(p.uv * 4.0, int2(4), 4, p.seed); \
                 s.color = float3(n); s.height = n * 8.0; return s; }";
    let told = bench.done(
        "material",
        json!({ "name": "felt", "code": tiled, "size": 128 }),
    );
    assert!(told.contains("tiles without a seam"), "{told}");
    for map in ["color", "normal", "orm", "height"] {
        assert!(
            bench.work(&format!("felt/felt_{map}.png")).is_file(),
            "{map}"
        );
    }

    let open = "Surface surface(Pixel p) { Surface s = {}; s.color = float3(p.uv.x); return s; }";
    let told = bench.done(
        "material",
        json!({ "name": "open", "code": open, "size": 128 }),
    );
    assert!(told.contains("A seam shows in color"), "{told}");
}

#[test]
fn whoever_watches_sees_the_picture_again_after_a_material() {
    let bench = Bench::new();
    bench.begin("hero");
    let code = "Surface surface(Pixel p) { Surface s = {}; return s; }";
    bench.done(
        "material",
        json!({ "name": "felt", "code": code, "size": 128 }),
    );
    let shown = || {
        let seen: Vec<Activity> = bench.seen.try_iter().collect();
        seen.into_iter().rev().find_map(|activity| match activity {
            Activity::Stands(shown) => Some(shown.name),
            _ => None,
        })
    };
    assert_eq!(shown().as_deref(), Some("felt"));
    bench.done("view", json!({}));
    assert_eq!(shown().as_deref(), Some("hero.psd"));
}

#[test]
fn two_workshops_open_the_same_picture_without_sharing_a_working_file() {
    let bench = Bench::new();
    bench.begin("photo");
    let given = bench.folder.path().join("given.psd");
    std::fs::copy(bench.work("photo.psd"), &given).expect("a given file");
    let other = Workshop::open(
        bench.folder.path().join("works"),
        |_| {},
        || Imaging::headless().map_err(|error| error.to_string()),
    )
    .expect("another workshop");
    let paint = |workshop: &Workshop, layer: &str| {
        let calls = [
            ("open", json!({ "path": given })),
            (
                "edit",
                json!({ "name": "Square", "steps": square(layer, "#00ff00") }),
            ),
        ];
        for (tool, input) in calls {
            let (answer, answered) = channel();
            workshop.order(order(tool, input).expect("it reads"), move |reply| {
                let _ = answer.send(reply.map(drop));
            });
            answered.recv().expect("an answer").expect("carried out");
        }
    };
    bench.done("open", json!({ "path": given }));
    paint(&other, "theirs");
    paint(&bench.workshop, "mine");
    assert_eq!(names(&bench.work("given.psd"))[0], "theirs");
    assert_eq!(names(&bench.work("given 2.psd"))[0], "mine");
}

#[test]
fn a_part_is_lifted_off_and_what_it_hid_is_filled() {
    let bench = Bench::new();
    bench.done(
        "new",
        json!({ "name": "face", "width": 64, "height": 64, "background": "#2060c0" }),
    );
    let told = bench.done(
        "edit",
        json!({ "name": "Eye apart", "steps": [
            { "op": "layer.new", "name": "art" },
            { "op": "draw.fill", "color": "#f0c8a0" },
            { "op": "select.rectangle", "rect": [20, 20, 16, 16] },
            { "op": "draw.fill", "color": "#201010" },
            { "op": "layer.lift", "layer": "art", "name": "eye" },
            { "op": "select.none" },
        ] }),
    );
    assert!(told.contains("eye"), "{told}");
    let color = |layer: &str, at: [u32; 2]| {
        let imaging = Imaging::headless().expect("a GPU");
        let document = Document::open(&bench.work("face.psd"), &imaging).expect("it opens");
        let layers = document.layers();
        let id = layers
            .iter()
            .find(|held| held.name == layer)
            .expect("the layer")
            .id;
        let alone = document.alone(id).expect("alone");
        let bytes = alone.to_rgba8().expect("its pixels");
        let place = ((at[1] * 64 + at[0]) * 4) as usize;
        [0, 1, 2, 3].map(|channel| bytes[place + channel])
    };
    assert_eq!(color("eye", [28, 28]), [0x20, 0x10, 0x10, 255]);
    assert_eq!(color("eye", [5, 5])[3], 0);
    let near = |found: [u8; 4], wanted: [u8; 4]| {
        found
            .iter()
            .zip(wanted)
            .all(|(one, other)| one.abs_diff(other) <= 2)
    };
    let filled = color("art", [28, 28]);
    assert!(near(filled, [0xf0, 0xc8, 0xa0, 255]), "{filled:?}");
    let refusal = bench
        .call(
            "edit",
            json!({ "name": "x", "steps": [{ "op": "layer.lift", "name": "y" }] }),
        )
        .expect_err("nothing is selected");
    assert!(refusal.contains("select"), "{refusal}");
}

#[test]
fn the_programs_of_the_guide_run() {
    let bench = Bench::new();
    bench.begin("hero");
    let guide = include_str!("../../../prompts/picture/guides/shaders.md");
    let mut count = 0;
    for part in guide.split('`') {
        if !part.starts_with("float4 paint(Pixel p) {") {
            continue;
        }
        bench.done(
            "edit",
            json!({ "name": "Guide", "steps": [
                { "op": "layer.new", "name": "shape" },
                { "op": "draw.path", "d": "M8 8 H40 V40 H8 Z", "fill": "#ffb38a" },
                { "op": "object.rasterize" },
                { "op": "draw.shader", "code": part,
                  "params": { "depth": 12, "wobble": 4, "size": 12, "along": 0.5 } },
            ] }),
        );
        count += 1;
    }
    assert_eq!(count, 3);
}
