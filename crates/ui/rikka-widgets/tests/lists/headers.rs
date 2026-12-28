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

#[derive(Default, State)]
struct Sections {
    additions: usize,
    selected: Option<usize>,
}

fn sections(sections: &Sections) -> Element {
    list([
        list_header("Section").on_action(MaterialSymbol::ADD, |sections: &mut Sections| {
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

fn clicked(at: Point) -> (usize, Option<usize>) {
    let mut ui = shown();
    press(&mut ui, at);
    ui.handle_event(Event::PointerReleased {
        position: at,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    });
    (ui.state().additions, ui.state().selected)
}

#[test]
fn a_header_acts_only_through_its_action_and_is_never_selected() {
    assert_eq!(clicked(LABEL), (0, None));
    assert_eq!(clicked(ACTION), (1, None));
}

#[test]
fn a_header_with_a_lift_is_carried() {
    let mut ui = shown();
    press(&mut ui, LABEL);
    ui.handle_event(Event::PointerMoved(Point::new(LABEL.x, LABEL.y + 40.0)));

    assert!(ui.take_drag_start().is_some());
    assert_eq!(ui.state().selected, None);
}
