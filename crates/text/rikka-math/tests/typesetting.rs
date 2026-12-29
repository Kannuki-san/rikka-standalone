use rikka_math::{Setting, Typeset, typeset};
use rikka_types::Color;

const SIZE: f32 = 16.0;

fn set(latex: &str, setting: Setting) -> Option<Typeset> {
    typeset(latex, setting, SIZE, Color::hex(0x20_30_40))
}

#[test]
fn common_formulas_are_typeset() {
    for latex in [
        r"x = \frac{-b \pm \sqrt{b^2-4ac}}{2a}",
        r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}",
        r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
        r"\begin{cases} 1 & x>0 \\ 0 & \text{otherwise} \end{cases}",
        r"\begin{aligned} a &= b+c \\ &= d \end{aligned}",
        r"\mathbb{R}, \hat{y}, \overline{AB}",
        r"\lim_{x \to 0} \frac{\sin x}{x} = 1",
    ] {
        let typeset = set(latex, Setting::Display).unwrap_or_else(|| panic!("{latex}"));
        let svg = String::from_utf8_lossy(typeset.svg()).into_owned();
        assert!(typeset.width() > 0.0 && typeset.ascent() > 0.0, "{latex}");
        assert!(svg.contains("<path"), "{latex}");
    }
}

#[test]
fn letters_outside_the_mathematics_font_come_from_the_session_fonts() {
    let latin = set(r"\text{} = 1", Setting::Inline).expect("a plain formula is typeset");
    let japanese = set(r"\text{速度} = 1", Setting::Inline).expect("Japanese text is typeset");

    assert!(japanese.width() > latin.width() + SIZE);
}

#[test]
fn what_cannot_be_set_right_is_refused() {
    for latex in [r"\undefinedcommand{x}", r"\ce{H2O}", r"\frac{1}{", ""] {
        assert_eq!(set(latex, Setting::Inline), None, "{latex}");
    }
}

#[test]
fn a_fraction_is_lower_within_a_line_than_on_its_own() {
    let latex = r"\frac{a}{b}";
    let inline = set(latex, Setting::Inline).expect("a fraction is typeset");
    let display = set(latex, Setting::Display).expect("a fraction is typeset");

    assert!(inline.height() < display.height());
}
