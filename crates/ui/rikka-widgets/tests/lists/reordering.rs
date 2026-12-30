use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rikka_renderer::Scene;
use rikka_theme::Theme;
use rikka_types::{Key, KeyCode, KeyLocation, Modifiers, Point, PointerButton, Rect, Size};
use rikka_ui::*;
use rikka_widgets::*;

const VIEW: Size = Size::new(300.0, 400.0);
const ROW: f32 = 40.0;
const SETTLED: Duration = Duration::from_secs(2);
const LIFTED: f32 = 24.0;
const FRAME: Duration = Duration::from_millis(16);
const FRAMES_BETWEEN_STOPS: usize = 4;
const FRAMES_TO_REST: usize = 40;
const LEAP: f32 = 8.0;
const NUDGE: f32 = 0.5;

#[derive(Clone, Copy, Debug)]
struct Drawn {
    row: &'static str,
    at: f32,
    visible: Rect,
}

type Drawings = Rc<RefCell<Vec<Drawn>>>;

struct Row {
    name: &'static str,
    drawings: Drawings,
}

impl Widget for Row {
    type State = ();

    fn layout(&self) -> Layout {
        Layout::row().size(Length::FILL, Length::px(ROW))
    }

    fn paint(&self, _state: &mut (), ctx: &mut PaintCtx<'_>) {
        self.drawings.borrow_mut().push(Drawn {
            row: self.name,
            at: ctx.bounds().y(),
            visible: ctx.visible(),
        });
    }
}

#[derive(State)]
struct Shelf {
    rows: Vec<&'static str>,
    selected: Option<&'static str>,
    chosen: Vec<usize>,
    activated: Vec<usize>,
    dropped_onto: Vec<DroppedOnto>,
    drawings: Drawings,
}

impl Shelf {
    fn reorder(&mut self, Reordered { rows, before }: Reordered) {
        let moved: Vec<&'static str> = self.rows.drain(rows.clone()).collect();
        let at = match before > rows.start {
            true => before - rows.len(),
            false => before,
        };
        self.rows.splice(at..at, moved);
    }
}

fn is_head(row: &str) -> bool {
    row.starts_with('#')
}

fn takes_drops(row: &str) -> bool {
    row.starts_with('+')
}

fn is_section(row: &str) -> bool {
    row.starts_with('%')
}

fn section_lift(rows: &[&'static str], index: usize) -> Lift {
    let first = rows.iter().position(|row| is_section(row)).unwrap_or(0);
    let (sections, contents): (Vec<usize>, Vec<usize>) =
        (first..rows.len()).partition(|at| is_section(rows[*at]));
    let end = sections
        .iter()
        .copied()
        .find(|section| *section > index)
        .unwrap_or(rows.len());
    Lift::new(index..end, sections.into_iter().chain([rows.len()])).folding(contents)
}

fn lift(rows: &[&'static str], index: usize) -> Option<Lift> {
    if is_section(rows.get(index)?) {
        return Some(section_lift(rows, index));
    }
    if !is_head(rows.get(index)?) {
        return None;
    }
    let heads = (0..rows.len()).filter(|at| is_head(rows[*at]));
    let end = heads
        .clone()
        .find(|head| *head > index)
        .unwrap_or(rows.len());
    let targets = (0..rows.len()).filter(|at| takes_drops(rows[*at]));
    Some(Lift::new(index..end, heads.chain([rows.len()])).onto(targets))
}

fn shelf_view(shelf: &Shelf) -> Element {
    let rows: Rc<[&'static str]> = shelf.rows.clone().into();
    let naming = Rc::clone(&rows);
    let selected = rows.iter().position(|row| Some(*row) == shelf.selected);
    let lifting = Rc::clone(&rows);
    let drawings = Rc::clone(&shelf.drawings);
    lazy_column(rows.len(), move |slot| {
        Element::new(Row {
            name: rows[slot.index],
            drawings: Rc::clone(&drawings),
        })
    })
    .uniform(ROW)
    .selected(selected)
    .named(move |index| hash_of(naming[index]))
    .reorders(move |index| lift(&lifting, index))
    .on_reorder(Shelf::reorder)
    .on_drop_onto(|shelf: &mut Shelf, dropped: DroppedOnto| shelf.dropped_onto.push(dropped))
    .on_select(|shelf: &mut Shelf, index: usize| shelf.chosen.push(index))
    .on_activate(|shelf: &mut Shelf, index: usize| shelf.activated.push(index))
    .activates_on_press(true)
    .shifts_by_keys()
    .fill()
    .build()
}

struct Harness {
    ui: TypedUi<Shelf>,
    scene: Scene,
    now: Instant,
}

impl Harness {
    fn new(rows: &[&'static str]) -> Harness {
        let shelf = Shelf {
            rows: rows.to_vec(),
            selected: None,
            chosen: Vec::new(),
            activated: Vec::new(),
            dropped_onto: Vec::new(),
            drawings: Drawings::default(),
        };
        let mut ui = TypedUi::new(shelf, shelf_view, Theme::dark());
        ui.set_viewport(VIEW, 1.0);
        let mut harness = Harness {
            ui,
            scene: Scene::new(),
            now: Instant::now(),
        };
        harness.settle();
        harness
    }

    fn settle(&mut self) {
        self.render_after(FRAME);
        self.render_after(SETTLED);
    }

    fn render_after(&mut self, elapsed: Duration) {
        self.now += elapsed;
        self.ui
            .render(Rendering::new(&mut self.scene).with_time(self.now));
    }

    fn frame(&mut self) -> Vec<Drawn> {
        self.ui.state().drawings.borrow_mut().clear();
        self.ui.request_frame();
        self.render_after(FRAME);
        self.ui.state().drawings.borrow().clone()
    }

    fn scroll(&mut self, by: f32) {
        self.ui.handle_event(Event::Scroll {
            source: ScrollSource::Wheel,
            position: row_center(1),
            delta: ScrollDelta::from_offset(Point::new(0.0, by)),
            modifiers: Modifiers::NONE,
        });
        self.settle();
    }

    fn top_of(&mut self, row: &str) -> Option<f32> {
        let drawn = self.frame();
        drawn
            .iter()
            .find(|drawn| drawn.row == row)
            .map(|drawn| drawn.at)
    }

    fn rows(&self) -> Vec<&'static str> {
        self.ui.state().rows.clone()
    }

    fn press(&mut self, index: usize) -> Point {
        let at = row_center(index);
        self.ui.handle_event(Event::PointerPressed {
            position: at,
            button: PointerButton::Primary,
            modifiers: Modifiers::default(),
        });
        at
    }

    fn release(&mut self, at: Point) {
        self.ui.handle_event(Event::PointerReleased {
            position: at,
            button: PointerButton::Primary,
            modifiers: Modifiers::default(),
        });
        self.settle();
    }

    fn shift(&mut self, key: Key) {
        self.ui.handle_event(Event::KeyPressed {
            key,
            code: KeyCode::UNKNOWN,
            location: KeyLocation::Standard,
            modifiers: Modifiers::ALT,
        });
        self.settle();
    }

    fn lift(&mut self, index: usize) -> String {
        let at = self.press(index);
        self.ui
            .handle_event(Event::PointerMoved(Point::new(at.x, at.y + LIFTED)));
        self.settle();
        let drag = self.ui.take_drag_start().expect("pressed row is lifted");
        drag.offer
            .mime_types()
            .find(|mime| mime.starts_with("application/x-rikka-reorder"))
            .expect("a lifted row offers its reorder type")
            .to_owned()
    }

    fn carry_to(&mut self, at: Point, mime: &str) {
        self.ui.handle_event(Event::DragMoved {
            position: at,
            offer: DragOffer::new([mime.to_owned()]),
        });
    }

    fn hover(&mut self, at: Point, mime: &str) -> Option<String> {
        self.carry_to(at, mime);
        self.settle();
        self.ui.drag_accepts().map(|accept| accept.mime.clone())
    }

    fn drop_at(&mut self, at: Point, mime: &str) {
        self.ui.handle_event(Event::DragDropped {
            position: at,
            offer: DragOffer::new([mime.to_owned()]),
            action: DragAction::Move,
        });
        self.settle();
        self.end(DragEnd::Landed(DragAction::Move));
    }

    fn end(&mut self, end: DragEnd) {
        self.ui.handle_event(Event::DragEnded(end));
        self.settle();
    }
}

fn row_center(index: usize) -> Point {
    Point::new(VIEW.width / 2.0, ROW * index as f32 + ROW / 2.0)
}

fn carried_top_at(top: f32) -> Point {
    Point::new(VIEW.width / 2.0, top + ROW / 2.0)
}

struct Neighbours {
    path: &'static str,
    carried: &'static str,
    at: Vec<(&'static str, f32)>,
}

impl Neighbours {
    fn glide(&mut self, harness: &mut Harness, frames: usize) {
        for frame in 0..frames {
            let drawn = harness.frame();
            for (row, was) in &mut self.at {
                let mut seen = false;
                for drawn in drawn.iter().filter(|drawn| drawn.row == *row) {
                    let (path, carried) = (self.path, self.carried);
                    assert!(
                        drawn.visible.height() > ROW - NUDGE,
                        "{path}: {row} is cut to {:?} in frame {frame} around {carried}",
                        drawn.visible
                    );
                    assert!(
                        (drawn.at - *was).abs() < LEAP,
                        "{path}: {row} leapt from {was} to {} in frame {frame}",
                        drawn.at
                    );
                    *was = drawn.at;
                    seen = true;
                }
                assert!(seen, "{}: {row} is missing in frame {frame}", self.path);
            }
        }
    }
}

#[test]
fn a_movable_row_activates_when_released_and_never_when_carried() {
    let mut harness = Harness::new(&["#a", "#b", "plain"]);

    let at = harness.press(1);
    assert!(harness.ui.state().activated.is_empty());
    harness.release(at);
    assert_eq!(harness.ui.state().activated, [1]);

    let mime = harness.lift(0);
    harness.drop_at(row_center(1), &mime);
    assert_eq!(harness.ui.state().activated, [1]);

    harness.press(2);
    assert_eq!(harness.ui.state().activated, [1, 2]);
}

#[test]
fn alt_arrows_move_the_selected_row_from_stop_to_stop() {
    let mut harness = Harness::new(&["#a", "a1", "#b", "b1", "#c"]);
    let at = harness.press(0);
    harness.release(at);
    harness.ui.update(|shelf| shelf.selected = Some("#a"));
    harness.settle();

    harness.shift(Key::ArrowUp);
    assert_eq!(harness.rows(), ["#a", "a1", "#b", "b1", "#c"]);
    harness.shift(Key::ArrowDown);
    assert_eq!(harness.rows(), ["#b", "b1", "#a", "a1", "#c"]);
    harness.shift(Key::ArrowDown);
    harness.shift(Key::ArrowDown);
    assert_eq!(harness.rows(), ["#b", "b1", "#c", "#a", "a1"]);
    harness.shift(Key::ArrowUp);
    assert_eq!(harness.rows(), ["#b", "b1", "#a", "a1", "#c"]);
}

#[test]
fn passed_rows_glide_whole_whichever_way_the_row_is_carried() {
    const ROWS: [&str; 5] = ["#a", "#b", "#c", "#d", "#e"];
    let paths: [(&str, usize, &[usize]); 7] = [
        ("one down", 1, &[2]),
        ("one up", 2, &[1]),
        ("down row by row", 0, &[1, 2, 3, 4]),
        ("up row by row", 4, &[3, 2, 1, 0]),
        ("up at once", 4, &[0]),
        ("down and back", 1, &[2, 3, 2, 1]),
        ("up and back", 3, &[2, 1, 2, 3]),
    ];
    for (path, lifted, stops) in paths {
        let mut harness = Harness::new(&ROWS);
        let mut neighbours = Neighbours {
            path,
            carried: ROWS[lifted],
            at: ROWS
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != lifted)
                .map(|(index, row)| (*row, ROW * index as f32))
                .collect(),
        };
        let mime = harness.lift(lifted);
        for stop in stops {
            harness.carry_to(carried_top_at(ROW * *stop as f32), &mime);
            neighbours.glide(&mut harness, FRAMES_BETWEEN_STOPS);
        }
        harness.ui.handle_event(Event::DragEnded(DragEnd::Aborted));
        neighbours.glide(&mut harness, FRAMES_TO_REST);
        for (row, at) in neighbours.at {
            let home = ROWS.iter().position(|name| *name == row).unwrap_or(0);
            assert!(
                (at - ROW * home as f32).abs() < NUDGE,
                "{path}: {row} rests at {at}"
            );
        }
    }
}

#[test]
fn rows_of_a_carried_group_fold_away_under_its_gap() {
    let mut harness = Harness::new(&["#one", "x", "y", "#two"]);
    let mime = harness.lift(0);
    harness.carry_to(carried_top_at(0.0), &mime);
    for frame in 0..FRAMES_TO_REST {
        for drawn in harness.frame() {
            let shows = drawn.visible.height() > NUDGE;
            assert!(
                drawn.row == "#one" || !shows || drawn.visible.y() > ROW - NUDGE,
                "{} shows through the gap at {:?} in frame {frame}",
                drawn.row,
                drawn.visible
            );
        }
    }
}

#[test]
fn row_dropped_lower_lands_between_the_rows_it_passed() {
    let mut harness = Harness::new(&["#a", "#b", "#c", "#d", "#e"]);
    let mime = harness.lift(1);
    let over = carried_top_at(ROW * 3.0);

    assert_eq!(harness.hover(over, &mime), Some(mime.clone()));
    harness.drop_at(over, &mime);

    assert_eq!(harness.rows(), ["#a", "#c", "#d", "#b", "#e"]);
    assert!(
        harness.ui.state().chosen.is_empty(),
        "lifting a row does not choose it"
    );
}

#[test]
fn row_held_over_the_middle_of_a_target_drops_onto_it() {
    let mut harness = Harness::new(&["#a", "#b", "+c", "#d"]);
    let mime = harness.lift(0);
    let over = carried_top_at(ROW * 1.5);

    assert_eq!(harness.hover(over, &mime), Some(mime.clone()));
    harness.drop_at(over, &mime);

    assert_eq!(harness.rows(), ["#a", "#b", "+c", "#d"]);
    assert_eq!(
        harness.ui.state().dropped_onto,
        [DroppedOnto {
            rows: 0..1,
            onto: 2
        }]
    );
}

#[test]
fn row_near_the_edge_of_a_target_lands_beside_it() {
    let mut harness = Harness::new(&["#a", "#b", "+c", "#d"]);
    let mime = harness.lift(0);
    let over = carried_top_at(ROW + ROW / 8.0);

    harness.hover(over, &mime);
    harness.drop_at(over, &mime);

    assert_eq!(harness.rows(), ["#b", "+c", "#a", "#d"]);
    assert!(harness.ui.state().dropped_onto.is_empty());
}

#[test]
fn rows_not_named_as_targets_only_take_the_run_between_them() {
    let mut harness = Harness::new(&["#a", "#b", "#c", "#d"]);
    let mime = harness.lift(0);
    let over = carried_top_at(ROW * 1.5);

    harness.hover(over, &mime);
    harness.drop_at(over, &mime);

    assert!(harness.ui.state().dropped_onto.is_empty());
    assert_eq!(harness.rows(), ["#b", "#a", "#c", "#d"]);
}

#[test]
fn group_carries_its_rows_and_lands_only_between_groups() {
    let mut harness = Harness::new(&["#one", "x", "y", "#two", "z", "#three"]);
    let mime = harness.lift(0);
    let over = carried_top_at(ROW + ROW / 8.0);

    harness.hover(over, &mime);
    harness.drop_at(over, &mime);

    assert_eq!(harness.rows(), ["#two", "z", "#one", "x", "y", "#three"]);
}

#[test]
fn folded_rows_leave_only_the_places_a_section_can_land_between() {
    const ROWS: [&str; 8] = ["%one", "a", "b", "%two", "c", "d", "e", "f"];
    const SWAPPED: [&str; 8] = ["%two", "c", "d", "e", "f", "%one", "a", "b"];
    for (lifted, top, landed) in [
        (0, ROW, SWAPPED),
        (3, 0.0, SWAPPED),
        (0, 0.0, ROWS),
        (3, ROW * 3.0, ROWS),
    ] {
        let mut harness = Harness::new(&ROWS);
        let mime = harness.lift(lifted);
        let over = carried_top_at(top);

        harness.hover(over, &mime);
        let mut visible: Vec<&str> = harness
            .frame()
            .into_iter()
            .filter(|drawn| drawn.visible.height() > NUDGE)
            .map(|drawn| drawn.row)
            .collect();
        visible.sort_unstable();
        visible.dedup();
        assert!(
            visible.iter().all(|row| is_section(row)),
            "{visible:?} shows while {} is carried",
            ROWS[lifted]
        );
        harness.drop_at(over, &mime);

        assert_eq!(harness.rows(), landed, "{} dropped at {top}", ROWS[lifted]);
    }
}

const LONG: [&str; 26] = [
    "p", "q", "r", "s", "%one", "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "%two", "k", "l",
    "m", "n", "o", "t", "u", "v", "w", "x",
];

#[test]
fn a_section_lifted_from_a_scrolled_list_moves_only_when_it_is_carried() {
    for (travel, is_moved) in [(0.0, false), (-ROW, true), (ROW, false)] {
        let mut harness = Harness::new(&LONG);
        harness.scroll(ROW * 13.0);
        assert_eq!(harness.top_of("%two"), Some(ROW * 2.0));
        let mime = harness.lift(2);
        let over = carried_top_at(ROW * 2.0 + travel);

        harness.hover(over, &mime);
        harness.hover(over, &mime);
        harness.drop_at(over, &mime);

        assert_eq!(harness.rows()[4] == "%two", is_moved, "carried by {travel}");
        assert_eq!(harness.rows() == LONG, !is_moved, "carried by {travel}");
    }
}

#[test]
fn folding_the_selected_row_away_does_not_scroll_back_to_it() {
    let mut harness = Harness::new(&LONG);
    harness.ui.update(|shelf| shelf.selected = Some("x"));
    harness.settle();
    harness.scroll(-ROW * LONG.len() as f32);
    assert_eq!(harness.top_of("p"), Some(0.0));

    let mime = harness.lift(4);
    harness.hover(carried_top_at(ROW * 4.0), &mime);
    harness.end(DragEnd::Aborted);

    assert_eq!(harness.top_of("p"), Some(0.0));
}

#[test]
fn group_dropped_past_the_last_row_moves_to_the_end() {
    let mut harness = Harness::new(&["#one", "x", "#two", "#three"]);
    let mime = harness.lift(0);
    let over = carried_top_at(ROW * 2.0);

    harness.hover(over, &mime);
    harness.drop_at(over, &mime);

    assert_eq!(harness.rows(), ["#two", "#three", "#one", "x"]);
}

#[test]
fn drag_that_leaves_the_list_changes_nothing() {
    let mut harness = Harness::new(&["#a", "#b", "#c"]);
    let mime = harness.lift(0);

    harness.hover(carried_top_at(ROW * 2.0), &mime);
    harness.ui.handle_event(Event::DragLeft);
    harness.settle();
    harness.end(DragEnd::Aborted);

    assert_eq!(harness.rows(), ["#a", "#b", "#c"]);
    let at = harness.press(2);
    harness.release(at);
    assert_eq!(harness.ui.state().chosen, [2]);
}

#[test]
fn reorderable_row_is_chosen_on_release_and_others_on_press() {
    let mut harness = Harness::new(&["#a", "child", "#b"]);

    let at = harness.press(2);
    assert!(harness.ui.state().chosen.is_empty());
    harness.release(at);
    assert_eq!(harness.ui.state().chosen, [2]);

    harness.press(1);
    assert_eq!(harness.ui.state().chosen, [2, 1]);
}
