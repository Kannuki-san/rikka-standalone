mod allocations;
mod fixture;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use rikka_image_edit::{BrightnessContrast, Imaging, Recipe};
use rikka_paint_document::{Document, Edit, Layer, LayerId, Placement};
use rikka_parallel::Threads;
use rikka_psd_render::Renderer;
use rikka_test_bench::{Arguments, millis};

use crate::allocations::{Counting, allocated};
use crate::fixture::Fixture;

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const UNDO_STEPS: usize = 20;

const FIXTURE: Fixture = Fixture {
    layers: 50,
    width: 4000,
    height: 3000,
};

const EDIT_SAMPLES: usize = 7;

const RENDER_SAMPLES: usize = 3;

#[derive(Clone, Copy)]
struct Sample {
    time: Duration,
    bytes: u64,
}

fn sampled<T>(run: impl FnOnce() -> T) -> (T, Sample) {
    let bytes = allocated();
    let start = Instant::now();
    let result = run();
    let time = start.elapsed();
    (
        result,
        Sample {
            time,
            bytes: allocated() - bytes,
        },
    )
}

fn report(name: &str, mut samples: Vec<Sample>) {
    let middle = samples.len() / 2;
    samples.sort_by_key(|sample| sample.time);
    let time = samples[middle].time;
    samples.sort_by_key(|sample| sample.bytes);
    let bytes = samples[middle].bytes;
    println!(
        "{name:<34} median {:>10.2} ms  allocated {:>10.1} MB  ({} samples)",
        millis(time),
        bytes as f64 / 1e6,
        samples.len()
    );
}

fn main() {
    let arguments = Arguments::read();
    let fixture = Fixture {
        layers: arguments.value("layers").unwrap_or(FIXTURE.layers),
        width: arguments.value("width").unwrap_or(FIXTURE.width),
        height: arguments.value("height").unwrap_or(FIXTURE.height),
    };
    println!(
        "fixture: {} layers of {}x{}",
        fixture.layers, fixture.width, fixture.height
    );
    let started = Instant::now();
    let psd = fixture.document();
    let bytes = psd.to_bytes().expect("the fixture writes");
    let path = scratch_path();
    std::fs::write(&path, &bytes).expect("the fixture is saved");
    println!(
        "fixture written: {:.1} MB in {:.1} s",
        bytes.len() as f64 / 1e6,
        started.elapsed().as_secs_f64()
    );
    drop(bytes);
    let imaging = Imaging::headless().expect("a Vulkan 1.4 device that can compute");
    let middle = format!("Layer {}", fixture.layers / 2);
    if arguments.picks("edits") {
        let mut document = Document::open(&path, &imaging).expect("the fixture opens");
        edits(&mut document, &middle);
    }
    if arguments.picks("undo") {
        let mut document = Document::open(&path, &imaging).expect("the fixture opens");
        undo(&mut document, &middle);
    }
    if arguments.picks("preview") {
        let mut document = Document::open(&path, &imaging).expect("the fixture opens");
        let top = format!("Layer {}", fixture.layers - 1);
        for name in [String::from("Layer 1"), middle, top] {
            preview(&mut document, &name);
        }
    }
    if arguments.picks("render") {
        render(&psd);
    }
    let _ = std::fs::remove_file(&path);
}

fn scratch_path() -> PathBuf {
    std::env::temp_dir().join(format!("rikka-paint-bench-{}.psd", std::process::id()))
}

fn layer_named(document: &Document, name: &str) -> LayerId {
    fn find(layers: &[Layer], name: &str) -> Option<LayerId> {
        layers.iter().find_map(|layer| match layer.name == name {
            true => Some(layer.id),
            false => find(&layer.children, name),
        })
    }
    find(&document.layers(), name).unwrap_or_else(|| panic!("no layer named {name}"))
}

fn edits(document: &mut Document, name: &str) {
    let layer = layer_named(document, name);
    let cases = [
        (
            "new layer",
            Edit::NewLayer {
                above: layer,
                name: String::from("New"),
            },
        ),
        (
            "move layer",
            Edit::MoveLayer {
                layer,
                to: Placement::Forward,
            },
        ),
        ("delete layer", Edit::DeleteLayer { layer }),
        ("merge down", Edit::MergeDown { layer }),
    ];
    for (name, edit) in cases {
        let mut timed = Vec::with_capacity(EDIT_SAMPLES);
        for _ in 0..EDIT_SAMPLES {
            let (change, sample) = sampled(|| document.apply(&edit));
            change.expect("the edit applies");
            timed.push(sample);
            document.apply(&Edit::Undo).expect("the edit undoes");
        }
        report(&format!("edits: {name}"), timed);
    }
}

fn undo(document: &mut Document, name: &str) {
    for step in 0..UNDO_STEPS {
        let to = match step % 2 {
            0 => Placement::Forward,
            _ => Placement::Backward,
        };
        let layer = layer_named(document, name);
        document
            .apply(&Edit::MoveLayer { layer, to })
            .expect("the move applies");
    }
    let retained = document.history().current();
    println!("undo: {retained} of {UNDO_STEPS} moves retained in history");
    let mut steps = Vec::with_capacity(retained);
    while document.history().can_undo() {
        let (change, sample) = sampled(|| document.apply(&Edit::Undo));
        change.expect("the step undoes");
        steps.push(sample);
    }
    let total: Duration = steps.iter().map(|sample| sample.time).sum();
    let bytes: u64 = steps.iter().map(|sample| sample.bytes).sum();
    println!(
        "undo: {} steps took {:.2} ms and allocated {:.1} MB in all",
        steps.len(),
        millis(total),
        bytes as f64 / 1e6
    );
    report("undo: one step", steps);
}

fn preview(document: &mut Document, name: &str) {
    let layer = layer_named(document, name);
    let recipe = |tick: usize| Recipe::new().then(BrightnessContrast::new(tick as f32 * 3.0, 0.0));
    let (tiles, first) = sampled(|| document.preview(layer, &recipe(1), 1.0));
    tiles.expect("the preview renders");
    report(&format!("preview {name}: first tick"), vec![first]);
    let mut ticks = Vec::with_capacity(EDIT_SAMPLES);
    for tick in 0..EDIT_SAMPLES {
        let (tiles, sample) = sampled(|| document.preview(layer, &recipe(tick + 2), 1.0));
        tiles.expect("the preview renders");
        ticks.push(sample);
    }
    report(&format!("preview {name}: tick"), ticks);
    document.end_preview();
}

fn digest(image: &rikka_psd::RgbaImage) -> u64 {
    image
        .pixels
        .iter()
        .flatten()
        .fold(0xcbf2_9ce4_8422_2325, |hash, value| {
            (hash ^ u64::from(value.to_bits())).wrapping_mul(0x0100_0000_01b3)
        })
}

fn render(psd: &rikka_psd::Document) {
    let mut timed = Vec::with_capacity(RENDER_SAMPLES);
    let mut digests = Vec::with_capacity(RENDER_SAMPLES);
    for _ in 0..RENDER_SAMPLES {
        let (image, sample) = sampled(|| rikka_psd_render::render_rgba(psd));
        digests.push(digest(&image.expect("the fixture renders")));
        timed.push(sample);
    }
    report("render: render_rgba", timed);
    println!("render: digest {:016x}", digests[0]);
    let mut alone = Vec::with_capacity(RENDER_SAMPLES);
    for _ in 0..RENDER_SAMPLES {
        let renderer = Renderer::new(psd).threads(Threads::ONE);
        let (image, sample) = sampled(|| renderer.render().map(|raster| renderer.to_rgba(&raster)));
        image.expect("the fixture renders");
        alone.push(sample);
    }
    report("render: one thread", alone);
}
