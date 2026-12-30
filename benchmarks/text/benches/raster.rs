use std::hint::black_box;
use std::process::ExitCode;

use bench_report::{Comparison, Mode, Result, Suite};
use rikka_test_fonts::find_loaded_font;
use rikka_text_font::{Font, FontFile, GlyphId, Location, Tag};
use text_parsers::{FONT_CASES, FontCase};
use text_raster::{
    FreeType, PreparedMasks, RikkaMasks, SwashMasks, raster_glyphs, subpixel_offset,
};

const SIZES: [u32; 2] = [16, 48];

fn main() -> ExitCode {
    Suite::run("text-raster", |suite| {
        for case in FONT_CASES {
            let subject = Subject::new(case);
            for ppem in SIZES {
                suite.compare(
                    &format!("font/{}-{ppem}", case.name),
                    Mode::Repeated,
                    |compared| {
                        rasterize::<Rikka>(compared, &subject, ppem)?;
                        rasterize::<Swash>(compared, &subject, ppem)?;
                        rasterize::<Freetype>(compared, &subject, ppem)
                    },
                )?;
            }
            if case.weight.is_some() {
                continue;
            }
            for ppem in SIZES {
                suite.compare(
                    &format!("prepared/{}-{ppem}", case.name),
                    Mode::Repeated,
                    |compared| {
                        rasterize::<RikkaPrepared>(compared, &subject, ppem)?;
                        rasterize::<Fontdue>(compared, &subject, ppem)
                    },
                )?;
            }
        }
        Ok(())
    })
}

struct Subject {
    case: FontCase,
    data: &'static [u8],
    font: Font<'static>,
    location: Location,
    glyphs: Vec<GlyphId>,
}

impl Subject {
    fn new(case: FontCase) -> Self {
        let data = find_loaded_font(case.file).expect("the font is installed");
        let font = FontFile::new(data)
            .and_then(|file| file.face(case.index))
            .expect("font should parse");
        let location = match case.weight {
            Some(weight) => font.location([(Tag::new(b"wght"), weight)]),
            None => Location::default(),
        };
        let glyphs = raster_glyphs(&font);
        Self {
            case,
            data,
            font,
            location,
            glyphs,
        }
    }
}

trait Rasterizer {
    const NAME: &'static str;

    fn new(subject: &Subject) -> Self;

    fn render(&mut self, subject: &Subject, ppem: f32) -> usize;
}

fn rasterize<R: Rasterizer>(
    compared: &mut Comparison<'_>,
    subject: &Subject,
    ppem: u32,
) -> Result<()> {
    let mut rasterizer = R::new(subject);
    compared.engine(R::NAME, |bencher| {
        bencher.iter(|| rasterizer.render(subject, black_box(ppem as f32)));
    })
}

struct Rikka(RikkaMasks);

impl Rasterizer for Rikka {
    const NAME: &'static str = "rikka";

    fn new(subject: &Subject) -> Self {
        Self(RikkaMasks::new().location(subject.location.clone()))
    }

    fn render(&mut self, subject: &Subject, ppem: f32) -> usize {
        subject
            .glyphs
            .iter()
            .enumerate()
            .map(|(index, &glyph)| {
                self.0
                    .render(&subject.font, glyph, ppem, subpixel_offset(index))
            })
            .sum()
    }
}

struct RikkaPrepared(PreparedMasks);

impl Rasterizer for RikkaPrepared {
    const NAME: &'static str = "rikka";

    fn new(subject: &Subject) -> Self {
        Self(PreparedMasks::new(
            &subject.font,
            &subject.glyphs,
            subject.location.clone(),
        ))
    }

    fn render(&mut self, subject: &Subject, ppem: f32) -> usize {
        self.0.render_all(&subject.glyphs, ppem)
    }
}

struct Fontdue(fontdue::Font);

impl Rasterizer for Fontdue {
    const NAME: &'static str = "fontdue";

    fn new(subject: &Subject) -> Self {
        let settings = fontdue::FontSettings {
            collection_index: subject.case.index,
            ..fontdue::FontSettings::default()
        };
        Self(
            fontdue::Font::from_bytes(subject.data, settings)
                .expect("fontdue should read the font"),
        )
    }

    fn render(&mut self, subject: &Subject, ppem: f32) -> usize {
        subject
            .glyphs
            .iter()
            .map(|glyph| self.0.rasterize_indexed(glyph.0, ppem).1.len())
            .sum()
    }
}

struct Swash {
    masks: SwashMasks,
    font: swash::FontRef<'static>,
}

impl Rasterizer for Swash {
    const NAME: &'static str = "swash";

    fn new(subject: &Subject) -> Self {
        Self {
            masks: SwashMasks::new().weight(subject.case.weight),
            font: swash::FontRef::from_index(subject.data, subject.case.index as usize)
                .expect("swash should read the font"),
        }
    }

    fn render(&mut self, subject: &Subject, ppem: f32) -> usize {
        let mut pixels = 0;
        self.masks
            .render_all(self.font, &subject.glyphs, ppem, |_, image| {
                pixels += image.data.len();
            });
        pixels
    }
}

struct Freetype(FreeType);

impl Rasterizer for Freetype {
    const NAME: &'static str = "freetype";

    fn new(subject: &Subject) -> Self {
        Self(
            FreeType::open(subject.data, subject.case.index)
                .expect("FreeType should read the font")
                .weight(subject.case.weight),
        )
    }

    fn render(&mut self, subject: &Subject, ppem: f32) -> usize {
        self.0.render_all(&subject.glyphs, ppem)
    }
}
