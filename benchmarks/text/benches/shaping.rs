use std::hint::black_box;
use std::process::ExitCode;

use bench_report::{Mode, Suite};
use rikka_test_fonts::find_loaded_font;
use text_shaping::{BENCHMARK_TEXTS, HarfBuzzEngine, HarfrustEngine, Prepared, RikkaEngine};

fn main() -> ExitCode {
    Suite::run("text-shaping", |suite| {
        for text in BENCHMARK_TEXTS {
            let data = find_loaded_font(text.font).expect("the font is installed");
            let prepared = Prepared::new(&text, text.text, data, false).expect("font should parse");
            suite.compare(text.group, Mode::Repeated, |case| {
                let engine =
                    RikkaEngine::new(&prepared).expect("rikka-text-shape should accept the font");
                let mut buffer = engine.buffer();
                case.engine("rikka", |bencher| {
                    bencher.iter(|| engine.shape(&mut buffer, black_box(&prepared.text)));
                })?;

                let mut harfbuzz =
                    HarfBuzzEngine::new(&prepared).expect("HarfBuzz should accept the font");
                case.engine("harfbuzz", |bencher| {
                    bencher.iter(|| harfbuzz.shape(black_box(&prepared.text)));
                })?;

                let harfrust =
                    HarfrustEngine::new(&prepared).expect("harfrust should accept the font");
                let (shaper, plan) = (harfrust.shaper(), harfrust.plan());
                let mut buffer = harfrust::Buffer::new();
                case.engine("harfrust", |bencher| {
                    bencher.iter(|| {
                        harfrust.shape(&shaper, &plan, black_box(&prepared.text), &mut buffer);
                        buffer.len()
                    });
                })
            })?;
        }
        Ok(())
    })
}
