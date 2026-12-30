use std::time::Duration;

use rikka_theme::Theme;
use rikka_types::{Modifiers, Point, PointerButton, Size};
use rikka_ui::*;
use rikka_widgets::{column, *};

use crate::common::Shown;

const VIEW: Size = Size::new(400.0, 300.0);
const SAID: &str = "@rikka wrote a post to select from";
const MENTION: std::ops::Range<usize> = 0..6;
const LINE: f32 = 20.0;

const ON_LINK: Point = Point::new(12.0, 10.0);
const ON_WORDS: Point = Point::new(120.0, 10.0);
const FAR_WORDS: Point = Point::new(200.0, 10.0);
const PAST_WORDS: Point = Point::new(VIEW.width - 40.0, 10.0);
const ON_QUOTE: Point = Point::new(120.0, LINE + 10.0);
const ON_BUTTON: Point = Point::new(120.0, LINE * 2.5);
const BELOW: Point = Point::new(120.0, VIEW.height - 10.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opened {
    Post,
    Quote,
    Mention,
    Button,
}

#[derive(State)]
struct Feed {
    subject: &'static str,
    is_withdrawn: bool,
    opened: Vec<Opened>,
    panes_pressed: usize,
}

fn feed_view(feed: &Feed) -> Element {
    let said = (!feed.is_withdrawn).then(|| {
        rich_text(SAID)
            .links(vec![MENTION])
            .on_link(|feed: &mut Feed, _: usize| feed.opened.push(Opened::Mention))
            .selectable((feed.subject, "said"))
            .fill_width()
            .height(LINE)
    });
    let quoted = rich_text(SAID)
        .selectable((feed.subject, "quoted"))
        .fill_width()
        .height(LINE);
    let labelled = rich_text(SAID).selectable((feed.subject, "labelled"));
    let post = container(
        column! {
            said;
            container(quoted)
                .on_press(|feed: &mut Feed| feed.opened.push(Opened::Quote))
                .fill_width();
            button(labelled)
                .on_press(|feed: &mut Feed| feed.opened.push(Opened::Button))
                .height(LINE);
        }
        .fill_width(),
    )
    .on_press(|feed: &mut Feed| feed.opened.push(Opened::Post))
    .fill_width();
    press_within(column! { post; })
        .on_press(|feed: &mut Feed| feed.panes_pressed += 1)
        .fill()
        .build()
}

fn shown(subject: &'static str) -> Shown<Feed> {
    let feed = Feed {
        subject,
        is_withdrawn: false,
        opened: Vec::new(),
        panes_pressed: 0,
    };
    let mut shown = Shown::new(TypedUi::new(feed, feed_view, Theme::dark()), VIEW);
    shown.frame(Duration::ZERO);
    shown
}

fn selected(subject: &'static str, text: &'static str) -> Option<String> {
    let region = text::selection::Region::new((subject, text));
    text::selection::selected(&text::selection::Part::whole(region, SAID))
}

#[test]
fn a_press_that_selects_nothing_reaches_what_holds_the_text() {
    let nudged = Point::new(ON_WORDS.x + 4.0, ON_WORDS.y);
    let blank = Point::new(PAST_WORDS.x + 20.0, PAST_WORDS.y);
    for (from, to, opened) in [
        (ON_WORDS, ON_WORDS, vec![Opened::Post]),
        (ON_WORDS, nudged, vec![Opened::Post]),
        (PAST_WORDS, blank, vec![Opened::Post]),
        (ON_QUOTE, ON_QUOTE, vec![Opened::Quote]),
        (ON_BUTTON, ON_BUTTON, vec![Opened::Button]),
        (ON_LINK, ON_LINK, vec![Opened::Mention]),
    ] {
        let mut shown = shown("clicked");
        shown.drag(from, to);
        assert_eq!(shown.ui.state().opened, opened, "{from:?} to {to:?}");
        assert_eq!(shown.ui.state().panes_pressed, 1, "{from:?} to {to:?}");
        assert_eq!(selected("clicked", "said"), None, "{from:?} to {to:?}");
    }
}

#[test]
fn a_drag_selects_and_opens_nothing() {
    for (from, to) in [(ON_WORDS, FAR_WORDS), (ON_LINK, FAR_WORDS)] {
        let mut shown = shown("dragged");
        shown.drag(from, to);
        assert!(selected("dragged", "said").is_some(), "{from:?} to {to:?}");
        assert_eq!(shown.ui.state().opened, [], "{from:?} to {to:?}");
    }
}

#[test]
fn a_drag_back_to_its_origin_is_no_click() {
    let mut shown = shown("returned");
    shown.press(ON_WORDS, PointerButton::Primary, Modifiers::NONE);
    shown.ui.handle_event(Event::PointerMoved(FAR_WORDS));
    shown.release(ON_WORDS, PointerButton::Primary, Modifiers::NONE);
    assert_eq!(shown.ui.state().opened, []);
}

#[test]
fn text_that_leaves_while_pressed_takes_the_click_with_it() {
    let mut shown = shown("withdrawn");
    shown.press(ON_WORDS, PointerButton::Primary, Modifiers::NONE);
    shown.ui.update(|feed| feed.is_withdrawn = true);
    shown.frame(Duration::from_secs(1));
    shown.release(ON_WORDS, PointerButton::Primary, Modifiers::NONE);
    assert_eq!(shown.ui.state().opened, []);
}

#[test]
fn a_release_outside_opens_nothing() {
    let mut shown = shown("left");
    shown.drag(PAST_WORDS, BELOW);
    assert_eq!(shown.ui.state().opened, []);
}

#[test]
fn a_click_that_clears_a_selection_only_clears_it() {
    for at in [Point::new(160.0, 10.0), PAST_WORDS] {
        let mut shown = shown("cleared");
        shown.drag(ON_WORDS, FAR_WORDS);
        shown.click(at, PointerButton::Primary, Modifiers::NONE);
        assert_eq!(selected("cleared", "said"), None, "{at:?}");
        assert_eq!(shown.ui.state().opened, [], "{at:?}");
    }
}

#[test]
fn a_selection_elsewhere_does_not_hold_back_a_click() {
    let mut shown = shown("elsewhere");
    shown.drag(ON_WORDS, FAR_WORDS);
    shown.click(ON_QUOTE, PointerButton::Primary, Modifiers::NONE);
    assert_eq!(selected("elsewhere", "said"), None);
    assert_eq!(shown.ui.state().opened, [Opened::Quote]);
}

#[test]
fn a_second_click_selects_a_word_and_opens_nothing_more() {
    let mut shown = shown("doubled");
    for _ in 0..2 {
        shown.click(ON_WORDS, PointerButton::Primary, Modifiers::NONE);
    }
    assert_eq!(shown.ui.state().opened, [Opened::Post]);
    assert!(selected("doubled", "said").is_some_and(|word| SAID.contains(&word)));
}
