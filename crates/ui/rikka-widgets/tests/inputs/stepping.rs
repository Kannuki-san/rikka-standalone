use rikka_theme::Theme;
use rikka_types::{Modifiers, Point, SCROLL_LINE, ScrollDelta, Size};
use rikka_ui::*;
use rikka_widgets::{column, *};

use crate::common::Shown;

const VIEW: Size = Size::new(200.0, 200.0);
const INNER: f32 = 80.0;
const OVER_INNER: Point = Point::new(100.0, 40.0);
const OVER_OUTER: Point = Point::new(100.0, 160.0);

#[derive(Default, State)]
struct Book {
    pages: Vec<i32>,
    months: Vec<i32>,
}

fn book_view(_: &Book) -> Element {
    stepping(column! {
        stepping(spacer())
            .on_step(|book: &mut Book, by: i32| book.months.push(by))
            .height(INNER);
        spacer().grow(1.0);
    })
    .on_step(|book: &mut Book, by: i32| book.pages.push(by))
    .fill()
    .build()
}

fn opened() -> Shown<Book> {
    let mut shown = Shown::new(
        TypedUi::new(Book::default(), book_view, Theme::dark()),
        VIEW,
    );
    shown.frame(std::time::Duration::ZERO);
    shown
}

fn scroll(shown: &mut Shown<Book>, position: Point, lines: (f32, f32), source: ScrollSource) {
    let offset = Point::new(lines.0 * SCROLL_LINE, lines.1 * SCROLL_LINE);
    shown.ui.handle_event(Event::Scroll {
        position,
        delta: ScrollDelta::from_offset(offset),
        modifiers: Modifiers::NONE,
        source,
    });
}

#[test]
fn scrolling_becomes_whole_steps() {
    use ScrollPhase::{Began, Ended, Moved};
    let wheel = ScrollSource::Wheel;
    let touch = ScrollSource::Continuous;
    type Scrolled = ((f32, f32), ScrollSource);
    let cases: [(&str, &[Scrolled], &[i32]); 7] = [
        ("a notch", &[((0.0, 1.0), wheel)], &[1]),
        ("a notch sideways", &[((-1.0, 0.0), wheel)], &[-1]),
        ("several notches at once", &[((0.0, 3.0), wheel)], &[3]),
        (
            "parts of a notch",
            &[((0.0, 0.5), wheel), ((0.0, 0.5), wheel)],
            &[1],
        ),
        (
            "turning back drops the part",
            &[((0.0, 0.75), wheel), ((0.0, -0.5), wheel)],
            &[],
        ),
        (
            "a long swipe",
            &[
                ((0.0, 0.5), touch(Began)),
                ((0.0, 4.0), touch(Moved)),
                ((0.0, 4.0), touch(Moved)),
                ((0.0, 0.0), touch(Ended)),
            ],
            &[1],
        ),
        (
            "two swipes",
            &[
                ((0.0, 2.0), touch(Began)),
                ((0.0, 0.0), touch(Ended)),
                ((0.0, -2.0), touch(Began)),
                ((0.0, 0.0), touch(Ended)),
            ],
            &[1, -1],
        ),
    ];
    for (name, scrolled, steps) in cases {
        let mut shown = opened();
        for (lines, source) in scrolled {
            scroll(&mut shown, OVER_OUTER, *lines, *source);
        }
        assert_eq!(shown.ui.state().pages, steps, "{name}");
    }
}

#[test]
fn the_innermost_one_under_the_pointer_steps() {
    let mut shown = opened();
    scroll(&mut shown, OVER_INNER, (0.0, 1.0), ScrollSource::Wheel);
    let book = shown.ui.state();
    assert_eq!(
        (book.months.as_slice(), book.pages.as_slice()),
        (&[1][..], &[][..])
    );
}
