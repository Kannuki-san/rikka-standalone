use rikka_renderer::Scene;
use rikka_theme::Theme;
use rikka_types::{Key, KeyCode, KeyLocation, Modifiers, Point, PointerButton, Size};
use rikka_ui::*;
use rikka_widgets::{column, row, *};

const VIEW: Size = Size::new(400.0, 220.0);
const BELOW: f32 = 120.0;

#[derive(State)]
struct Header {
    pressed: usize,
}

impl Header {
    fn pressed(&mut self) {
        self.pressed += 1;
    }
}

fn view(_: &Header) -> Element {
    let page = column! {
        row! {
            text("コメント 12,345 件").title().grow(1.0);
            segmented(0).segments(["Top", "Newest"]);
        }
        .align_items(Align::Center)
        .fill_width();
        button("Below")
            .on_press(Header::pressed)
            .fill_width()
            .height(Length::px(BELOW));
    }
    .width(Length::px(VIEW.width));
    scrollable(container(page).align_x(Align::Center).fill_width())
        .fill()
        .build()
}

#[test]
fn growing_title_beside_segmented_keeps_one_line() {
    let mut scene = Scene::new();
    let mut ui = TypedUi::new(Header { pressed: 0 }, view, Theme::dark());
    ui.set_viewport(VIEW, 1.0);
    ui.render(&mut scene);
    let at = Point::new(VIEW.width / 2.0, BELOW);
    ui.handle_event(Event::PointerMoved(at));
    ui.handle_event(Event::PointerPressed {
        position: at,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    });
    ui.handle_event(Event::PointerReleased {
        position: at,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    });
    assert_eq!(ui.state().pressed, 1);
}

const TRACK: Size = Size::new(300.0, 60.0);

#[derive(State)]
struct Tabs {
    shown: usize,
    disabled: Vec<usize>,
}

fn tabs(tabs: &Tabs) -> Element {
    segmented(tabs.shown)
        .segments(["a", "b", "c"])
        .disabled(tabs.disabled.clone())
        .on_select(|tabs: &mut Tabs, index: usize| tabs.shown = index)
        .fill_width()
        .build()
}

fn shown_after(shown: usize, disabled: &[usize], events: &[Event]) -> usize {
    let mut scene = Scene::new();
    let state = Tabs {
        shown,
        disabled: disabled.to_vec(),
    };
    let mut ui = TypedUi::new(state, tabs, Theme::dark());
    ui.set_viewport(TRACK, 1.0);
    ui.render(&mut scene);
    for event in events {
        ui.handle_event(event.clone());
        ui.render(&mut scene);
    }
    ui.state().shown
}

fn press(segment: usize) -> Event {
    Event::PointerPressed {
        position: Point::new(TRACK.width * (segment as f32 + 0.5) / 3.0, 15.0),
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    }
}

fn key(key: Key) -> Event {
    Event::KeyPressed {
        key,
        code: KeyCode::UNKNOWN,
        location: KeyLocation::Standard,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn disabled_segments_are_never_chosen() {
    for (what, shown, disabled, events, expected) in [
        ("press", 0, &[1][..], vec![press(1)], 0),
        ("press beside", 0, &[1], vec![press(2)], 2),
        (
            "right skips",
            0,
            &[1],
            vec![press(0), key(Key::ArrowRight)],
            2,
        ),
        (
            "left skips",
            2,
            &[1],
            vec![press(2), key(Key::ArrowLeft)],
            0,
        ),
        (
            "right stays",
            1,
            &[2],
            vec![press(1), key(Key::ArrowRight)],
            1,
        ),
        ("home skips", 2, &[0], vec![press(2), key(Key::Home)], 1),
        ("end skips", 0, &[2], vec![press(0), key(Key::End)], 1),
        ("leaving by press", 1, &[1, 2], vec![press(0)], 0),
        (
            "leaving by key",
            1,
            &[1, 2],
            vec![press(1), key(Key::ArrowLeft)],
            0,
        ),
        ("only one left", 0, &[1, 2], vec![press(2)], 0),
    ] {
        assert_eq!(shown_after(shown, disabled, &events), expected, "{what}");
    }
}
