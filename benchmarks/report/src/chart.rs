use std::fmt::Write;

use crate::engines::{Engine, RIKKA};
use crate::error::Result;
use crate::format::shown;
use crate::results::Case;

const FONT: &str =
    "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'Noto Sans', Helvetica, Arial, sans-serif";

const WIDTH: f64 = 880.0;
const COLUMN_GAP: f64 = 40.0;
const COLUMNS: usize = 2;
const GROUPS_IN_ONE_COLUMN: usize = 1;
const NAMES: f64 = 92.0;
const VALUES: f64 = 78.0;
const LABEL: f64 = 24.0;
const ROW: f64 = 20.0;
const BAR: f64 = 12.0;
const GROUP_GAP: f64 = 18.0;
const SMALLEST_BAR: f64 = 2.0;
const WHISKER: f64 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Scheme {
    Light,
    Dark,
}

struct Colors {
    text: &'static str,
    muted: &'static str,
    track: &'static str,
    rikka: &'static str,
    other: &'static str,
    whisker: &'static str,
}

impl Scheme {
    pub(crate) const ALL: [Self; 2] = [Self::Light, Self::Dark];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    fn colors(self) -> Colors {
        match self {
            Self::Light => Colors {
                text: "#1f2328",
                muted: "#59636e",
                track: "#eff2f5",
                rikka: "#2f7fd1",
                other: "#a9b4c0",
                whisker: "#1f2328",
            },
            Self::Dark => Colors {
                text: "#f0f6fc",
                muted: "#9198a1",
                track: "#1f242c",
                rikka: "#6cb2f5",
                other: "#535d69",
                whisker: "#f0f6fc",
            },
        }
    }
}

pub(crate) fn chart(title: &str, groups: &[(&str, &Case)], scheme: Scheme) -> Result<String> {
    let colors = scheme.colors();
    let columns = match groups.len() <= GROUPS_IN_ONE_COLUMN {
        true => 1,
        false => COLUMNS,
    };
    let width = (WIDTH - COLUMN_GAP * (columns - 1) as f64) / columns as f64;
    let mut body = String::new();
    let mut top = 0.0;
    for line in groups.chunks(columns) {
        let mut tallest: f64 = 0.0;
        for (column, (label, case)) in line.iter().enumerate() {
            let left = column as f64 * (width + COLUMN_GAP);
            draw_group(&mut body, label, case, (left, top), width, &colors)?;
            tallest = tallest.max(LABEL + ROW * case.measured.len() as f64);
        }
        top += tallest + GROUP_GAP;
    }
    let height = top - GROUP_GAP;
    let title = escaped(title);
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" \
         viewBox=\"0 0 {WIDTH} {height}\" role=\"img\" aria-label=\"{title}\" \
         font-family=\"{FONT}\" font-size=\"12\">\n<title>{title}</title>\n{body}</svg>\n"
    ))
}

fn draw_group(
    out: &mut String,
    label: &str,
    case: &Case,
    (left, top): (f64, f64),
    width: f64,
    colors: &Colors,
) -> Result<()> {
    let bars = left + NAMES;
    let room = width - NAMES - VALUES;
    let scale = room / case.largest();
    let mut line = |text: String| {
        out.push_str(&text);
        out.push('\n');
    };
    line(format!(
        "<text x=\"{left}\" y=\"{}\" font-size=\"13\" font-weight=\"600\" fill=\"{}\">{}</text>",
        top + 14.0,
        colors.text,
        escaped(label)
    ));
    for (row, one) in case.measured.iter().enumerate() {
        let is_rikka = one.engine == RIKKA;
        let middle = top + LABEL + ROW * (row as f64 + 0.5);
        let bar_top = middle - BAR / 2.0;
        let baseline = middle + 4.0;
        let length = (one.value * scale).max(SMALLEST_BAR);
        let (ink, weight, fill) = match is_rikka {
            true => (colors.text, 600, colors.rikka),
            false => (colors.muted, 400, colors.other),
        };
        line(format!(
            "<text x=\"{:.1}\" y=\"{baseline:.1}\" text-anchor=\"end\" font-weight=\"{weight}\" \
             fill=\"{ink}\">{}</text>",
            bars - 8.0,
            escaped(Engine::named(&one.engine)?.name)
        ));
        line(format!(
            "<rect x=\"{bars:.1}\" y=\"{bar_top:.1}\" width=\"{room:.1}\" height=\"{BAR}\" \
             rx=\"3\" fill=\"{}\"/>",
            colors.track
        ));
        line(format!(
            "<rect x=\"{bars:.1}\" y=\"{bar_top:.1}\" width=\"{length:.1}\" height=\"{BAR}\" \
             rx=\"{:.1}\" fill=\"{fill}\"/>",
            (length / 2.0).min(3.0)
        ));
        let (low, high) = (bars + one.low * scale, bars + one.high * scale);
        if high - low >= 1.0 {
            line(whisker(low, high, middle, colors.whisker));
        }
        line(format!(
            "<text x=\"{:.1}\" y=\"{baseline:.1}\" font-weight=\"{weight}\" \
             fill=\"{ink}\">{}</text>",
            bars + room + 10.0,
            shown(case.unit, one.value)
        ));
    }
    Ok(())
}

fn whisker(low: f64, high: f64, middle: f64, color: &str) -> String {
    let half = WHISKER / 2.0;
    let mut path = String::new();
    write!(
        path,
        "M{low:.1} {:.1}v{WHISKER}M{low:.1} {middle:.1}H{high:.1}M{high:.1} {:.1}v{WHISKER}",
        middle - half,
        middle - half
    )
    .expect("a string takes any text");
    format!("<path d=\"{path}\" stroke=\"{color}\" stroke-opacity=\"0.7\" fill=\"none\"/>")
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
