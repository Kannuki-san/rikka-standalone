use std::fmt::Write;

use mathrax::{FontFace, FontId, PositionedGlyph};
use rikka_text_catalog::{FaceMatch, FallbackRequest, Family, Query, catalog};
use rikka_text_font::{Font, GlyphId, OutlineScratch};

use crate::outline::PathData;

/// A session font for letters the mathematics font lacks, such as Japanese in `\text`.
pub(crate) struct Fallback {
    face: FaceMatch,
    font: Font<'static>,
    measured: FontFace<'static>,
}

impl Fallback {
    pub(crate) fn measured(&self) -> &FontFace<'static> {
        &self.measured
    }

    pub(crate) fn id(&self) -> FontId {
        self.measured.id()
    }

    pub(crate) fn draw(&self, svg: &mut String, size: f32, fill: &str, glyphs: &[PositionedGlyph]) {
        let location = catalog().location(&self.face, size);
        let scale = size / f32::from(self.font.units_per_em());
        let mut scratch = OutlineScratch::default();
        for glyph in glyphs {
            let mut path = PathData::new(glyph.x, glyph.y, scale);
            let drawn =
                self.font
                    .outline(GlyphId(glyph.glyph_id), &location, &mut scratch, &mut path);
            if drawn.is_ok() {
                let _ = write!(svg, r#"<path d="{}" fill="{fill}"/>"#, path.finish());
            }
        }
    }
}

/// The fonts covering every letter of `latex` that `mathematics` lacks, or `None` when some
/// letter is in no font.
pub(crate) fn fallbacks(latex: &str, mathematics: &FontFace<'_>) -> Option<Vec<Fallback>> {
    let mut found: Vec<Fallback> = Vec::new();
    let mut letter_bytes = [0; 4];
    let missing = latex
        .chars()
        .filter(|letter| !letter.is_ascii() && mathematics.glyph_index(*letter).is_none());
    for letter in missing {
        if found
            .iter()
            .any(|fallback| fallback.measured.glyph_index(letter).is_some())
        {
            continue;
        }
        let catalog = catalog();
        let primary = catalog.query(&Query::new([Family::SansSerif]))?;
        let cluster = letter.encode_utf8(&mut letter_bytes);
        let face = catalog.fallback(&FallbackRequest::new(primary, cluster));
        let font = catalog.font(face.face())?;
        let measured = FontFace::from_text_slice(font.data(), font.face_index()).ok()?;
        measured.glyph_index(letter)?;
        found.push(Fallback {
            face,
            font,
            measured,
        });
    }
    Some(found)
}
