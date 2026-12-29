use std::sync::{Arc, LazyLock, OnceLock};

use mathrax::{
    Diagnostic, DiagnosticLevel, DisplayItem, DisplayList, DisplayStyle, FontFace, MathInput,
    RenderOptions,
};
use rikka_cache::Cache;
use rikka_types::Color;

use crate::fallback::{Fallback, fallbacks};

const BUDGET: usize = 4 * 1024 * 1024;

/// How a formula is set: small within a line of text, or at full size on lines of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Setting {
    Inline,
    Display,
}

/// A typeset formula: an SVG picture and where it sits on the line.
#[derive(Clone, Debug, PartialEq)]
pub struct Typeset {
    svg: Arc<[u8]>,
    width: f32,
    ascent: f32,
    descent: f32,
}

impl Typeset {
    #[must_use]
    pub fn svg(&self) -> &Arc<[u8]> {
        &self.svg
    }

    #[must_use]
    pub fn width(&self) -> f32 {
        self.width
    }

    /// How far the formula rises above the baseline.
    #[must_use]
    pub fn ascent(&self) -> f32 {
        self.ascent
    }

    /// How far the formula reaches below the baseline.
    #[must_use]
    pub fn descent(&self) -> f32 {
        self.descent
    }

    #[must_use]
    pub fn height(&self) -> f32 {
        self.ascent + self.descent
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    latex: Box<str>,
    setting: Setting,
    size: u32,
    color: String,
}

/// Typesets `latex`, or answers `None` when it is malformed or uses something unsupported, so
/// that the caller shows the source rather than a wrong formula.
#[must_use]
pub fn typeset(latex: &str, setting: Setting, size: f32, color: Color) -> Option<Typeset> {
    static TYPESET: OnceLock<Cache<Key, Option<Typeset>>> = OnceLock::new();
    let kept = TYPESET.get_or_init(|| Cache::new(BUDGET));
    let key = Key {
        latex: latex.into(),
        setting,
        size: size.to_bits(),
        color: color.to_hex(),
    };
    if let Some(known) = kept.get(&key) {
        return known;
    }
    let made = set(latex, setting, size, &key.color);
    let bytes = latex.len() + made.as_ref().map_or(0, |typeset| typeset.svg.len());
    kept.insert(key, made.clone(), bytes);
    made
}

fn mathematics() -> Option<&'static FontFace<'static>> {
    static FONT: LazyLock<Option<FontFace<'static>>> =
        LazyLock::new(|| FontFace::default_math().ok());
    FONT.as_ref()
}

fn set(latex: &str, setting: Setting, size: f32, color: &str) -> Option<Typeset> {
    let font = mathematics()?;
    let formula = mathrax::parse(MathInput::Latex(latex)).ok()?;
    if is_degraded(formula.diagnostics()) {
        return None;
    }
    let fallbacks = fallbacks(latex, font)?;
    let measured: Vec<&FontFace<'_>> = fallbacks.iter().map(Fallback::measured).collect();
    let options = RenderOptions {
        font_size: size,
        display_style: match setting {
            Setting::Inline => DisplayStyle::Inline,
            Setting::Display => DisplayStyle::Display,
        },
        color: Some(color.to_owned()),
    };
    let laid = mathrax::layout_with_fallbacks(&formula, font, &measured, &options).ok()?;
    if is_degraded(&laid.diagnostics) {
        return None;
    }
    drawn(laid, font, &fallbacks, color)
}

fn is_degraded(diagnostics: &[Diagnostic]) -> bool {
    diagnostics
        .iter()
        .any(|diagnostic| diagnostic.level == DiagnosticLevel::Unsupported)
}

fn drawn(
    mut laid: DisplayList,
    font: &FontFace<'_>,
    fallbacks: &[Fallback],
    color: &str,
) -> Option<Typeset> {
    let ink = laid.ink_bounds;
    let left = ink.min_x.min(0.0);
    let width = ink.max_x.max(laid.metrics.advance_width) - left;
    let ascent = laid.metrics.ascent.max(-ink.min_y);
    let descent = laid.metrics.descent.max(ink.max_y);
    let height = ascent + descent;
    if !(width > 0.0 && height > 0.0 && width.is_finite() && height.is_finite()) {
        return None;
    }

    let mut letters = String::new();
    laid.items.retain(|item| {
        let DisplayItem::GlyphRun {
            font_id,
            font_size,
            color: own,
            glyphs,
        } = item
        else {
            return true;
        };
        let Some(fallback) = fallbacks.iter().find(|fallback| fallback.id() == *font_id) else {
            return true;
        };
        let fill = own.as_deref().filter(|own| is_plain(own)).unwrap_or(color);
        fallback.draw(&mut letters, *font_size, fill, glyphs);
        false
    });
    let formula = mathrax::to_svg_fragment(&laid, font);
    let top = -ascent;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="{left} {top} {width} {height}">{formula}{letters}</svg>"#
    );
    Some(Typeset {
        svg: svg.into_bytes().into(),
        width,
        ascent,
        descent,
    })
}

fn is_plain(color: &str) -> bool {
    color
        .chars()
        .all(|letter| letter.is_ascii_alphanumeric() || letter == '#')
}
