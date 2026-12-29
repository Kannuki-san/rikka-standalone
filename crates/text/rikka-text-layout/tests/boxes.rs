use rikka_text_layout::{LayoutParams, Paragraph, ParagraphLayout, StyleSpan, Wrap};

use crate::support::{assert_close, inter, natural_width, params, row_texts, wrapped};

const BOX: f32 = 60.0;

fn boxed(before: &str, source: &str, after: &str, params: &LayoutParams) -> ParagraphLayout {
    let text = format!("{before}{source}{after}");
    let range = before.len()..before.len() + source.len();
    Paragraph::new(&text, &inter())
        .spans(&[StyleSpan::new(range).box_width(BOX)])
        .shape()
        .layout(params)
}

#[test]
fn a_box_takes_its_own_width_whatever_its_text_and_the_font_size() {
    for source in ["$x$", "$\\frac{a}{b} + 速度$"] {
        for font_size in [16.0, 32.0] {
            let params = LayoutParams {
                font_size,
                ..params()
            };
            let alone = boxed("", source, "", &params);
            assert_close(alone.width(), BOX, source);
        }
    }

    let amid = boxed("before ", "$x + y$", " after", &params());
    let before = natural_width("before |") - natural_width("|");
    let around = before + natural_width(" after");
    assert_close(amid.width(), around + BOX, "a box amid words");
}

#[test]
fn lines_never_break_inside_a_box() {
    for wrap in [Wrap::Word, Wrap::WordOrGlyph, Wrap::Glyph] {
        let layout = boxed("one two ", "$a + b - c$", " three", &wrapped(70.0, wrap));
        let rows = row_texts(&layout);
        assert!(rows.len() > 1, "{wrap:?}: {rows:?}");
        assert!(
            rows.iter().any(|row| row.contains("$a + b - c$")),
            "{wrap:?}: {rows:?}"
        );
    }
}

#[test]
fn a_box_leaves_the_baseline_where_the_words_put_it() {
    let plain = boxed("word", "", "", &params());
    let alone = boxed("", "$x$", "", &params());
    let mixed = boxed("word ", "$x$", "", &params());

    for (what, layout) in [("alone", &alone), ("mixed", &mixed)] {
        assert_close(
            layout.rows()[0].baseline(),
            plain.rows()[0].baseline(),
            what,
        );
    }
}
