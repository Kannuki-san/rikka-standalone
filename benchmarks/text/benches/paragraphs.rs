use std::hint::black_box;
use std::path::PathBuf;
use std::process::ExitCode;

use bench_report::{Comparison, Mode, Result, Suite};
use rikka_text_layout::ShapedParagraph;
use text_paragraphs::{CosmicParagraphs, ParleyParagraphs, RikkaParagraphs};
use text_samples::paragraph_cases;

fn main() -> ExitCode {
    Suite::run("text-paragraphs", |suite| {
        for sample in paragraph_cases() {
            let fonts = RikkaParagraphs::new().font_files(&sample.text);
            suite.compare(
                &format!("shape-and-lay/{}", sample.name),
                Mode::Repeated,
                |case| {
                    shape_and_lay::<Rikka>(case, &fonts, &sample.text)?;
                    shape_and_lay::<CosmicParagraphs>(case, &fonts, &sample.text)?;
                    shape_and_lay::<ParleyParagraphs>(case, &fonts, &sample.text)
                },
            )?;
            suite.compare(
                &format!("relayout/{}", sample.name),
                Mode::Repeated,
                |case| {
                    relayout::<Rikka>(case, &fonts, &sample.text)?;
                    relayout::<CosmicParagraphs>(case, &fonts, &sample.text)?;
                    relayout::<ParleyParagraphs>(case, &fonts, &sample.text)
                },
            )?;
        }
        Ok(())
    })
}

trait Typesetter {
    const NAME: &'static str;

    fn new(fonts: &[PathBuf]) -> Self;

    fn shape_and_lay(&mut self, text: &str) -> usize;

    fn relay(&mut self, wide: bool) -> usize;
}

struct Rikka {
    paragraphs: RikkaParagraphs,
    shaped: Option<ShapedParagraph>,
}

impl Typesetter for Rikka {
    const NAME: &'static str = "rikka";

    fn new(_: &[PathBuf]) -> Self {
        Self {
            paragraphs: RikkaParagraphs::new(),
            shaped: None,
        }
    }

    fn shape_and_lay(&mut self, text: &str) -> usize {
        let shaped = self.paragraphs.shape(text);
        let rows = self.paragraphs.lay(&shaped, true);
        self.shaped = Some(shaped);
        rows
    }

    fn relay(&mut self, wide: bool) -> usize {
        let shaped = self.shaped.as_ref().expect("paragraph should be shaped");
        self.paragraphs.lay(shaped, wide)
    }
}

impl Typesetter for CosmicParagraphs {
    const NAME: &'static str = "cosmic-text";

    fn new(fonts: &[PathBuf]) -> Self {
        CosmicParagraphs::new(fonts)
    }

    fn shape_and_lay(&mut self, text: &str) -> usize {
        CosmicParagraphs::shape_and_lay(self, text)
    }

    fn relay(&mut self, wide: bool) -> usize {
        self.lay(wide)
    }
}

impl Typesetter for ParleyParagraphs {
    const NAME: &'static str = "parley";

    fn new(fonts: &[PathBuf]) -> Self {
        ParleyParagraphs::new(fonts)
    }

    fn shape_and_lay(&mut self, text: &str) -> usize {
        ParleyParagraphs::shape_and_lay(self, text)
    }

    fn relay(&mut self, wide: bool) -> usize {
        self.lay(wide)
    }
}

fn warmed<T: Typesetter>(fonts: &[PathBuf], text: &str) -> T {
    let mut typesetter = T::new(fonts);
    typesetter.shape_and_lay(text);
    typesetter
}

fn shape_and_lay<T: Typesetter>(
    case: &mut Comparison<'_>,
    fonts: &[PathBuf],
    text: &str,
) -> Result<()> {
    let mut typesetter: T = warmed(fonts, text);
    case.engine(T::NAME, |bencher| {
        bencher.iter(|| typesetter.shape_and_lay(black_box(text)));
    })
}

fn relayout<T: Typesetter>(case: &mut Comparison<'_>, fonts: &[PathBuf], text: &str) -> Result<()> {
    let mut typesetter: T = warmed(fonts, text);
    let mut wide = false;
    case.engine(T::NAME, |bencher| {
        bencher.iter(|| {
            wide = !wide;
            typesetter.relay(wide)
        });
    })
}
