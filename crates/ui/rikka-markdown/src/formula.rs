use std::ops::Range;

use rikka_math::{Setting, Typeset};
use rikka_text::TextSpan;
use rikka_types::{Color, Size};
use rikka_ui::ImageSource;
use rikka_widgets::Inlay;

const CAP_HEIGHT: f32 = 0.72;
const CLEARANCE: f32 = 2.0;

/// Mathematics put in place of `range` of a text.
pub(crate) struct Formula {
    pub(crate) span: TextSpan,
    pub(crate) inlay: Inlay,
}

impl Formula {
    pub(crate) fn typeset(
        latex: &str,
        setting: Setting,
        size: f32,
        color: Color,
        range: Range<usize>,
    ) -> Option<Formula> {
        let typeset = rikka_math::typeset(latex, setting, size, color)?;
        Some(Formula {
            span: TextSpan::new(range.clone()).box_width(typeset.width()),
            inlay: inlay(&typeset, range),
        })
    }
}

fn inlay(typeset: &Typeset, range: Range<usize>) -> Inlay {
    Inlay {
        range,
        image: ImageSource::vector(typeset.svg().clone()),
        size: Size::new(typeset.width(), typeset.height()),
        ascent: typeset.ascent(),
    }
}

/// The LaTeX of a formula on one line, as its text is laid out.
pub(crate) fn one_line(latex: &str) -> String {
    latex.split_whitespace().collect::<Vec<&str>>().join(" ")
}

/// The least line height, `leading` or more, whose every line holds `inlays` in text of `size`.
pub(crate) fn roomy_leading(leading: f32, size: f32, inlays: &[Inlay]) -> f32 {
    let cap = size * CAP_HEIGHT;
    inlays
        .iter()
        .map(|inlay| {
            let descent = inlay.size.height - inlay.ascent;
            (2.0 * inlay.ascent - cap).max(2.0 * descent + cap) + CLEARANCE
        })
        .fold(leading, f32::max)
        .ceil()
}
