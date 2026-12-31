use std::time::Instant;

use rikka_renderer::Scene;
use rikka_theme::Theme;
use rikka_types::{DragAction, Modifiers, Point, PointerButton, Size};
use rikka_ui::{
    DragEnd, DragIcon, DragStart, Element, Event, EventCtx, Layout, Length, Offer, Rendering,
    State, TypedUi, Widget,
};

const VIEW: Size = Size::new(200.0, 100.0);

struct Lifted;

impl Widget for Lifted {
    type State = ();

    fn layout(&self) -> Layout {
        Layout::row().size(Length::px(VIEW.width), Length::px(VIEW.height))
    }

    fn event(&self, (): &mut (), event: &Event, ctx: &mut EventCtx<'_>) {
        if let Event::PointerPressed { .. } = event {
            let icon = DragIcon::new(VIEW, Point::ZERO, ctx.theme().clone(), Element::empty);
            ctx.start_drag(
                DragStart::new(Offer::text("held"), icon)
                    .on_end(|shelf: &mut Shelf, end: DragEnd| shelf.ended.push(end)),
            );
        }
    }
}

#[derive(State)]
struct Shelf {
    open: bool,
    ended: Vec<DragEnd>,
}

fn view(shelf: &Shelf) -> Element {
    match shelf.open {
        true => Element::new(Lifted),
        false => Element::empty(),
    }
}

const LANDED: DragEnd = DragEnd::Landed(DragAction::Copy);

fn opened(scene: &mut Scene) -> TypedUi<Shelf> {
    let shelf = Shelf {
        open: true,
        ended: Vec::new(),
    };
    let mut ui = TypedUi::new(shelf, view, Theme::dark());
    ui.set_viewport(VIEW, 1.0);
    ui.render(Rendering::new(scene).with_time(Instant::now()));
    ui
}

fn press(ui: &mut TypedUi<Shelf>) -> Option<DragStart> {
    ui.handle_event(Event::PointerPressed {
        position: Point::new(50.0, 50.0),
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    });
    ui.take_drag_start()
}

#[test]
fn a_drag_started_before_the_last_one_ended_is_refused_alone() {
    let mut ui = opened(&mut Scene::new());
    assert!(press(&mut ui).is_some());

    assert!(press(&mut ui).is_none());
    ui.handle_event(Event::DragEnded(LANDED));

    ui.update(|shelf| assert_eq!(shelf.ended, [DragEnd::Aborted, LANDED]));
    assert!(press(&mut ui).is_some());
}

#[test]
fn a_drag_reports_its_end_after_its_widget_is_gone() {
    let mut scene = Scene::new();
    let mut ui = opened(&mut scene);
    assert!(press(&mut ui).is_some());

    ui.update(|shelf| shelf.open = false);
    ui.render(Rendering::new(&mut scene).with_time(Instant::now()));
    ui.handle_event(Event::DragEnded(LANDED));
    ui.handle_event(Event::DragEnded(DragEnd::Aborted));

    ui.update(|shelf| assert_eq!(shelf.ended, [LANDED]));
}
