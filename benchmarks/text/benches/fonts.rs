use std::hint::black_box;
use std::process::ExitCode;

use bench_report::{Comparison, Mode, Result, Suite};
use rikka_test_fonts::find_loaded_font;
use rikka_text_font::FontFile;
use text_parsers::{FONT_CASES, FontCase, RikkaParser, SkrifaParser, TtfParser, codepoints};
use text_raster::{FreeType, raster_glyphs};

fn main() -> ExitCode {
    Suite::run("text-fonts", |suite| {
        for case in FONT_CASES {
            let data = find_loaded_font(case.file).expect("the font is installed");
            if case.weight.is_none() {
                suite.compare(
                    &format!("parse/{}", case.name),
                    Mode::Repeated,
                    |compared| {
                        parse::<RikkaParser>(compared, data, &case)?;
                        parse::<SkrifaParser>(compared, data, &case)?;
                        parse::<TtfParser>(compared, data, &case)?;
                        compared.engine("freetype", |bencher| {
                            bencher.iter(|| FreeType::open(black_box(data), case.index).is_some());
                        })
                    },
                )?;
                suite.compare(
                    &format!("characters/{}", case.name),
                    Mode::Repeated,
                    |compared| {
                        characters::<RikkaParser>(compared, data, &case)?;
                        characters::<SkrifaParser>(compared, data, &case)?;
                        characters::<TtfParser>(compared, data, &case)
                    },
                )?;
            }
            suite.compare(
                &format!("outlines/{}", case.name),
                Mode::Repeated,
                |compared| {
                    outlines::<RikkaParser>(compared, data, &case)?;
                    outlines::<SkrifaParser>(compared, data, &case)?;
                    outlines::<TtfParser>(compared, data, &case)?;
                    freetype_outlines(compared, data, &case)
                },
            )?;
            suite.compare(
                &format!("advances/{}", case.name),
                Mode::Repeated,
                |compared| {
                    advances::<RikkaParser>(compared, data, &case)?;
                    advances::<SkrifaParser>(compared, data, &case)?;
                    advances::<TtfParser>(compared, data, &case)
                },
            )?;
        }
        Ok(())
    })
}

trait Parser: Sized {
    const NAME: &'static str;

    type Glyph: Copy;

    fn open(data: &'static [u8], case: &FontCase) -> Option<Self>;

    fn parse(data: &'static [u8], index: u32) -> usize;

    fn glyphs(&self, codepoints: &[u32]) -> Vec<Self::Glyph>;

    fn outlines(&mut self, glyphs: &[Self::Glyph]) -> usize;

    fn advances(&self, glyphs: &[Self::Glyph]) -> Vec<f32>;
}

macro_rules! parser {
    ($parser:ident, $name:literal, $glyph:ty) => {
        impl Parser for $parser {
            const NAME: &'static str = $name;

            type Glyph = $glyph;

            fn open(data: &'static [u8], case: &FontCase) -> Option<Self> {
                $parser::open(data, case)
            }

            fn parse(data: &'static [u8], index: u32) -> usize {
                $parser::parse(data, index)
            }

            fn glyphs(&self, codepoints: &[u32]) -> Vec<Self::Glyph> {
                $parser::glyphs(self, codepoints)
            }

            fn outlines(&mut self, glyphs: &[Self::Glyph]) -> usize {
                $parser::outlines(self, glyphs)
            }

            fn advances(&self, glyphs: &[Self::Glyph]) -> Vec<f32> {
                $parser::advances(self, glyphs)
            }
        }
    };
}

parser!(RikkaParser, "rikka", rikka_text_font::GlyphId);
parser!(SkrifaParser, "skrifa", skrifa::GlyphId);
parser!(TtfParser, "ttf-parser", ttf_parser::GlyphId);

fn opened<P: Parser>(data: &'static [u8], case: &FontCase) -> P {
    P::open(data, case).expect("every parser reads the font")
}

fn parse<P: Parser>(
    compared: &mut Comparison<'_>,
    data: &'static [u8],
    case: &FontCase,
) -> Result<()> {
    compared.engine(P::NAME, |bencher| {
        bencher.iter(|| P::parse(black_box(data), case.index));
    })
}

fn characters<P: Parser>(
    compared: &mut Comparison<'_>,
    data: &'static [u8],
    case: &FontCase,
) -> Result<()> {
    let parser: P = opened(data, case);
    let codepoints = codepoints();
    compared.engine(P::NAME, |bencher| {
        bencher.iter(|| parser.glyphs(black_box(&codepoints)).len());
    })
}

fn outlines<P: Parser>(
    compared: &mut Comparison<'_>,
    data: &'static [u8],
    case: &FontCase,
) -> Result<()> {
    let mut parser: P = opened(data, case);
    let glyphs = parser.glyphs(&codepoints());
    compared.engine(P::NAME, |bencher| {
        bencher.iter(|| parser.outlines(black_box(&glyphs)));
    })
}

fn freetype_outlines(
    compared: &mut Comparison<'_>,
    data: &'static [u8],
    case: &FontCase,
) -> Result<()> {
    let font = FontFile::new(data)
        .and_then(|file| file.face(case.index))
        .expect("font should parse");
    let glyphs = raster_glyphs(&font);
    let mut freetype = FreeType::open(data, case.index)
        .expect("FreeType should read the font")
        .weight(case.weight);
    compared.engine("freetype", |bencher| {
        bencher.iter(|| {
            glyphs
                .iter()
                .map(|&glyph| freetype.outline_segments(glyph))
                .sum::<usize>()
        });
    })
}

fn advances<P: Parser>(
    compared: &mut Comparison<'_>,
    data: &'static [u8],
    case: &FontCase,
) -> Result<()> {
    let parser: P = opened(data, case);
    let glyphs = parser.glyphs(&codepoints());
    compared.engine(P::NAME, |bencher| {
        bencher.iter(|| parser.advances(black_box(&glyphs)).len());
    })
}
