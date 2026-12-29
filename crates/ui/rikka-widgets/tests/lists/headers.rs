use std::time::{Duration, Instant};

use rikka_renderer::Scene;
use rikka_symbols::MaterialSymbol;
use rikka_theme::Theme;
use rikka_types::{Modifiers, Point, PointerButton, Size};
use rikka_ui::*;
use rikka_widgets::*;

const VIEW: Size = Size::new(240.0, 200.0);
const SETTLED: Duration = Duration::from_secs(2);
const LABEL: Point = Point::new(30.0, 12.0);
const ACTION: Point = Point::new(VIEW.width - 16.0, 12.0);
const ROW: Point = Point::new(30.0, 44.0);
const TIP_WAITS: [u64; 4] = [600, 700, 900, 1300];

#[derive(Default, State)]
struct Sections {
    additions: usize,
    selected: Option<usize>,
}

fn sections(sections: &Sections) -> Element {
    list([
        list_header("Section").on_action(MaterialSymbol::ADD, "Add", |sections: &mut Sections| {
            sections.additions += 1;
        }),
        list_item("Row"),
    ])
    .selected(sections.selected)
    .on_select(|sections: &mut Sections, row: usize| sections.selected = Some(row))
    .reorders(|index| (index == 0).then(|| Lift::new(0..1, [0, 2])))
    .fill()
    .build()
}

fn shown() -> TypedUi<Sections> {
    let mut scene = Scene::new();
    let mut ui = TypedUi::new(Sections::default(), sections, Theme::dark());
    ui.set_viewport(VIEW, 1.0);
    let now = Instant::now();
    ui.render(Rendering::new(&mut scene).with_time(now));
    ui.render(Rendering::new(&mut scene).with_time(now + SETTLED));
    ui
}

fn press(ui: &mut TypedUi<Sections>, at: Point) {
    ui.handle_event(Event::PointerMoved(at));
    ui.handle_event(Event::PointerPressed {
        position: at,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    });
}

fn dragged(from: Point, to: Point) -> (usize, Option<usize>) {
    let mut ui = shown();
    press(&mut ui, from);
    ui.handle_event(Event::PointerMoved(to));
    ui.handle_event(Event::PointerReleased {
        position: to,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    });
    (ui.state().additions, ui.state().selected)
}

fn clicked(at: Point) -> (usize, Option<usize>) {
    dragged(at, at)
}

#[test]
fn a_header_acts_only_through_its_action_and_is_never_selected() {
    assert_eq!(clicked(LABEL), (0, None));
    assert_eq!(clicked(ACTION), (1, None));
}

#[test]
fn an_action_released_elsewhere_does_nothing() {
    assert_eq!(dragged(ACTION, LABEL), (0, None));
    assert_eq!(dragged(ACTION, ROW), (0, None));
}

#[test]
fn an_action_names_itself_under_the_pointer() {
    for (at, named) in [(LABEL, false), (ACTION, true)] {
        let mut ui = shown();
        let mut scene = Scene::new();
        ui.handle_event(Event::PointerMoved(at));
        let from = Instant::now() + SETTLED;
        for millis in TIP_WAITS {
            let now = from + Duration::from_millis(millis);
            ui.render(Rendering::new(&mut scene).with_time(now));
        }
        assert_eq!(ui.dump().contains("\"Add\""), named, "{at:?}");
    }
}

#[test]
fn an_always_shown_action_needs_no_pointer_and_leaves_room_for_the_end() {
    let acting = |item: ListItem| item.on_action(MaterialSymbol::ADD, "Add", |(): &mut ()| {});
    let row = || acting(list_item("Row").trailing("now"));
    for (item, icons, ends) in [
        (acting(list_header("Section")), 0, 0),
        (acting(list_header("Section")).action_always_shown(), 1, 0),
        (row(), 0, 1),
        (row().action_always_shown(), 1, 1),
    ] {
        let mut scene = Scene::new();
        let mut ui = TypedUi::new(
            (),
            move |(): &()| list([item.clone()]).fill().build(),
            Theme::dark(),
        );
        ui.set_viewport(VIEW, 1.0);
        ui.render(Rendering::new(&mut scene));
        let dump = ui.dump();
        assert_eq!(dump.matches("· icon").count(), icons, "{dump}");
        assert_eq!(dump.matches("\"now\"").count(), ends, "{dump}");
    }
}

#[test]
fn a_header_with_a_lift_is_carried() {
    let mut ui = shown();
    press(&mut ui, LABEL);
    ui.handle_event(Event::PointerMoved(Point::new(LABEL.x, LABEL.y + 40.0)));

    assert!(ui.take_drag_start().is_some());
    assert_eq!(ui.state().selected, None);
}
