use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};

use ade_video_tools::order;
use ade_video_workshop::{Activity, Folders, Workshop};
use rikka_image::Image;
use rikka_image_edit::Imaging;
use rikka_tool::Progress;
use rikka_video_project::Document;
use serde_json::{Value, json};
use tempfile::TempDir;

struct Bench {
    workshop: Workshop,
    seen: Arc<Mutex<Vec<Activity>>>,
    folder: TempDir,
}

impl Bench {
    fn new() -> Bench {
        let folder = tempfile::tempdir().expect("a folder");
        let seen: Arc<Mutex<Vec<Activity>>> = Arc::default();
        let told = Arc::clone(&seen);
        let workshop = Workshop::open(
            Folders {
                works: folder.path().join("works"),
                analyses: None,
            },
            move |activity| told.lock().expect("the list").push(activity),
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
        self.workshop
            .order(order, Progress::unfollowed(), move |reply| {
                let _ = answer.send(reply.map(|reply| reply.text().to_owned()));
            });
        answered.recv().expect("the workshop answers")
    }

    fn done(&self, tool: &str, input: Value) -> String {
        self.call(tool, input)
            .unwrap_or_else(|refusal| panic!("{tool} was refused: {refusal}"))
    }

    fn work(&self, name: &str) -> PathBuf {
        self.folder.path().join("works").join(name)
    }

    fn titled(&self, name: &str) {
        self.done("new", json!({ "name": name }));
        self.done(
            "edit",
            json!({ "name": "Title", "steps": [
                { "op": "timeline.format", "width": 320, "height": 180 },
                { "op": "item.shape", "shape": "rectangle", "width": 320, "height": 180,
                  "fill": "#204080", "at": 0, "length": 12, "as": "ground" },
            ] }),
        );
    }
}

fn clips(path: &Path) -> usize {
    let document = Document::open(path).expect("the working file opens");
    document.project().clips().count()
}

#[test]
fn every_change_is_in_the_working_file() {
    let bench = Bench::new();
    bench.titled("intro");
    assert_eq!(clips(&bench.work("intro.rcut")), 1);
    bench.done("history", json!({ "action": "undo" }));
    assert_eq!(clips(&bench.work("intro.rcut")), 0);
}

#[test]
fn an_opened_project_is_never_written_to() {
    let bench = Bench::new();
    bench.titled("intro");
    let given = bench.folder.path().join("given.rcut");
    bench.done("save", json!({ "path": given }));
    let before = std::fs::read(&given).expect("its bytes");
    bench.done("open", json!({ "path": given }));
    bench.done(
        "edit",
        json!({ "name": "Text", "steps": [{ "op": "item.text", "text": "Hi", "at": 0, "length": 5 }] }),
    );
    assert_eq!(std::fs::read(&given).expect("its bytes"), before);
    assert_eq!(clips(&bench.work("given.rcut")), 2);
}

#[test]
fn a_film_is_written_and_can_be_cut_again() {
    let bench = Bench::new();
    bench.titled("intro");
    let told = bench.done("export", json!({ "quality": "small" }));
    let film = bench.work("intro.mp4");
    assert!(told.contains("12 frames"), "{told}");
    assert!(film.is_file());
    let rendered = {
        let seen = bench.seen.lock().expect("the list");
        seen.iter()
            .any(|activity| matches!(activity, Activity::Renders { total: 12, .. }))
    };
    assert!(rendered, "the watcher follows the export");

    bench.done("new", json!({ "name": "second" }));
    bench.done(
        "edit",
        json!({ "name": "Lay", "steps": [
            { "op": "clip.lay", "excerpts": [{ "media": film, "from": 2, "to": 8 }] },
        ], "view": true }),
    );
    let told = bench.done("project", json!({}));
    assert!(told.contains("intro.mp4"), "{told}");
}

#[test]
fn a_failing_step_leaves_everything_as_it_was() {
    let bench = Bench::new();
    bench.titled("intro");
    let refusal = bench
        .call(
            "edit",
            json!({ "name": "Broken", "steps": [
                { "op": "item.text", "text": "kept?", "at": 0, "length": 5 },
                { "op": "clip.delete", "clips": ["c999"] },
            ] }),
        )
        .expect_err("the second step fails");
    assert!(refusal.contains("Nothing was changed"), "{refusal}");
    assert_eq!(clips(&bench.work("intro.rcut")), 1);
}

#[test]
fn work_needs_an_open_project() {
    let bench = Bench::new();
    let refusal = bench
        .call("project", json!({}))
        .expect_err("nothing is open");
    assert!(refusal.contains("Video_New"), "{refusal}");
}

#[test]
fn a_picture_is_laid_for_as_long_as_asked() {
    let bench = Bench::new();
    bench.titled("intro");
    let card = bench.folder.path().join("card.png");
    Image::from_rgba8(8, 4, vec![200; 8 * 4 * 4])
        .and_then(|picture| picture.save(&card))
        .expect("a picture");
    let listed = bench.done("media", json!({ "paths": [bench.folder.path()] }));
    assert!(listed.contains("still picture 8×4"), "{listed}");
    bench.done("view", json!({ "source": card }));
    let refusal = bench
        .call("shots", json!({ "media": card }))
        .expect_err("it has no shots");
    assert!(refusal.contains("still picture"), "{refusal}");
    let told = bench.done(
        "edit",
        json!({ "name": "Card", "steps": [
            { "op": "clip.lay", "excerpts": [{ "media": card, "from": 0, "to": 900 }] },
        ] }),
    );
    assert!(told.contains("(9"), "{told}");
}

#[test]
fn a_program_paints_a_clip_and_is_rewritten() {
    let bench = Bench::new();
    bench.titled("intro");
    let told = bench.done(
        "edit",
        json!({ "name": "Glow", "steps": [
            { "op": "item.shader", "code": "float4 paint(Pixel p) { return float4(p.uv, k.b, 1.0); }",
              "params": { "b": 0.5 }, "at": 0, "length": 12, "as": "sky" },
            { "op": "animate.key", "clip": "sky", "property": "effect.1.b",
              "keys": [{ "at": 0, "value": 0 }, { "at": 10, "value": 1 }] },
        ], "view": true }),
    );
    let kept = bench.work("shaders").join("Glow.slang");
    assert!(told.contains("Glow.slang") && kept.is_file(), "{told}");

    let refusal = bench
        .call(
            "edit",
            json!({ "name": "Broken", "steps": [
                { "op": "item.shader", "code": "float4 paint(Pixel p) { while (true) {} }" },
            ] }),
        )
        .expect_err("it may never end");
    assert!(refusal.contains("Nothing was changed"), "{refusal}");

    std::fs::write(
        &kept,
        "float4 paint(Pixel p) { return float4(k.b, k.r, 0.0, p.layer.a); }",
    )
    .expect("written");
    let read = || {
        let project = bench.done("project", json!({}));
        let from = project.find("shader").expect("the shader is listed");
        let line = &project[project[..from].rfind('\n').map_or(0, |at| at + 1)..];
        let id = line
            .trim_start()
            .split(' ')
            .next()
            .expect("an id")
            .to_owned();
        let clip = bench.done("project", json!({ "clip": id }));
        (id, clip)
    };
    let (id, _) = read();
    bench.done(
        "edit",
        json!({ "name": "Redder", "steps": [
            { "op": "effect.set", "clip": id, "slot": 1, "file": kept, "params": { "b": 1, "r": 0.2 } },
            { "op": "effect.set", "clip": id, "slot": 1, "params": { "r": 0.4 } },
        ] }),
    );
    let (_, clip) = read();
    assert!(clip.contains("k.r") && clip.contains("0.4"), "{clip}");
    assert!(clip.contains("effect.1.b"), "the keys stay: {clip}");
}

#[test]
fn the_programs_of_the_guide_run() {
    let bench = Bench::new();
    bench.titled("intro");
    let guide = include_str!("../../../prompts/video/guides/shaders.md");
    let programs = guide
        .split('`')
        .filter(|part| part.starts_with("float4 paint(Pixel p) {"));
    let mut count = 0;
    for program in programs {
        bench.done(
            "edit",
            json!({ "name": "Guide", "steps": [
                { "op": "item.text", "text": "Light", "at": 0, "length": 12, "as": "title" },
                { "op": "effect.add", "clips": ["title"], "code": program, "reach": 80,
                  "params": { "t": 0.5 } },
            ], "view": { "at": [6] } }),
        );
        count += 1;
    }
    assert_eq!(count, 3);
}

#[test]
fn what_others_write_to_the_working_file_is_shown_and_told_once() {
    let bench = Bench::new();
    bench.titled("intro");
    let file = bench.work("intro.rcut");
    let earlier = std::fs::read(&file).expect("its bytes");
    bench.done(
        "edit",
        json!({ "name": "Text", "steps": [{ "op": "item.text", "text": "Hi", "at": 0, "length": 5 }] }),
    );
    std::fs::remove_file(&file).expect("removed");
    std::fs::write(&file, earlier).expect("put back");
    bench.workshop.refresher()();

    let told = bench.done("project", json!({}));
    assert!(told.contains("outside this workshop"), "{told}");
    let shown = {
        let seen = bench.seen.lock().expect("the list");
        seen.iter().rev().find_map(|activity| match activity {
            Activity::Stands(shown) => Some(shown.project.clips().count()),
            _ => None,
        })
    };
    assert_eq!(shown, Some(1));
    let told = bench.done("project", json!({}));
    assert!(!told.contains("outside this workshop"), "{told}");
}
