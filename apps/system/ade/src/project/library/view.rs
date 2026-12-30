use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use rikka_app::prelude::*;
use rikka_widgets::{column, row};

use crate::labels;
use crate::notice::notice;
use crate::project::library::entries::{Entry, entries, listed, roots};
use crate::project::library::search::{submit, typed};
use crate::project::library::state::{Library, Picking, Scope};
use crate::project::realm::name_of;
use crate::project::shelf;
use crate::project::sidebar::Standing;
use crate::project::stepping::{paged, stepped};
use crate::workbench::{FrameId, Workbench};

const WIDTH: f32 = 760.0;
const SCOPE_WIDTH: f32 = 200.0;
const BACK_GLYPH: f32 = 18.0;
const READING_GLYPH: f32 = 14.0;
const STAGE: &str = "ade-library-stage";
const ERASING: &str = "ade-library-erasing";
const BROWSING: &str = "ade-library-browsing";
const FOUND: &str = "ade-library-found";
const NOTHING: &str = "ade-library-nothing";
const NONE: &str = "ade-library-none";
const READING: &str = "ade-library-reading";

pub(in crate::project) fn page(workbench: &Workbench, frame: &FrameId) -> Element {
    let frame = *frame;
    let (Some(library), Some(here)) = (workbench.library(frame), workbench.here()) else {
        return Element::empty();
    };
    let _minute = here.minute();
    let entries = entries(workbench, library);
    let shown = entries.as_deref().unwrap_or_default();
    let body = column! {
        heading(frame);
        search_field(library.typed())
            .placeholder(tr!("ade.library.placeholder"))
            .control_size(ControlSize::Large)
            .autofocus(true)
            .claims_focus(true)
            .on_change(move |workbench: &mut Workbench| typed(workbench, frame))
            .on_submit(move |workbench: &mut Workbench| submit(workbench, frame))
            .on_key(move |workbench: &mut Workbench, key: Key, modifiers: Modifiers| {
                pressed(workbench, frame, key, modifiers)
            })
            .fill_width();
        tools(workbench, library, shown, frame);
        column! {
            collapsible(library.trouble().map(|trouble| undeleted(trouble, frame))).fill_width();
            container(threads(workbench, library, entries.as_deref(), frame))
                .grow(1.0)
                .fill_width();
        }
        .grow(1.0)
        .fill_width();
    }
    .gap(Space::NORMAL)
    .max_width(WIDTH)
    .fill_width()
    .fill_height();
    let stage = container(body)
        .on_chord(
            Key::Escape,
            Modifiers::NONE,
            move |workbench: &mut Workbench| back_out(workbench, frame),
        )
        .align_x(Align::Center)
        .padding(Inset::exact(24.0, 28.0, 0.0, 28.0))
        .fill()
        .build()
        .keyed(STAGE);
    let mut layers = vec![stage];
    layers.extend(erasing(library, shown, frame));
    column_of(layers).fill().any()
}

fn undeleted(trouble: &Arc<str>, frame: FrameId) -> impl View {
    container(
        notice(MaterialSymbol::ERROR, Arc::clone(trouble), palette().danger).on_dismiss(
            tr!("ade.files.dismiss"),
            move |workbench: &mut Workbench| with(workbench, frame, Library::dismiss_trouble),
        ),
    )
    .padding(Inset::exact(0.0, 0.0, 8.0, 0.0))
    .fill_width()
}

fn heading(frame: FrameId) -> impl View {
    row! {
        button(icon(MaterialSymbol::ARROW_BACK).extent(Length::px(BACK_GLYPH)))
            .icon_only()
            .ghost()
            .on_press(move |workbench: &mut Workbench| workbench.close_library(frame))
            .tooltip(tr!("ade.library.back"));
        text(tr!("ade.library.title")).heading().semibold();
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
}

fn tools(
    workbench: &Workbench,
    library: &Library,
    shown: &[Entry<'_>],
    frame: FrameId,
) -> impl View {
    let (status, actions) = match library.picking() {
        Some(picking) => picked(picking, shown, frame),
        None => (
            count(library, shown.len()),
            motion::swap(
                "browse",
                button(text(tr!("ade.library.pick")))
                    .ghost()
                    .enabled(!shown.is_empty())
                    .on_press(move |workbench: &mut Workbench| {
                        with(workbench, frame, Library::begin_picking);
                    }),
            ),
        ),
    };
    row! {
        scope(workbench, library, frame);
        container(status).grow(1.0);
        container(actions);
    }
    .gap(Space::NORMAL)
    .align_items(Align::Center)
    .fill_width()
}

fn scope(workbench: &Workbench, library: &Library, frame: FrameId) -> impl View {
    let roots: Rc<[PathBuf]> = roots(workbench).map(ToOwned::to_owned).collect();
    let selected = match library.scope() {
        Scope::Everything => Some(0),
        Scope::Within(within) => roots
            .iter()
            .position(|root| root == within)
            .map(|at| at + 1),
    };
    let names = roots.iter().map(|root| Label::from(name_of(root)));
    combo(selected)
        .options(std::iter::once(tr!("ade.library.everything")).chain(names))
        .on_select(move |workbench: &mut Workbench, index: usize| {
            let scope = index
                .checked_sub(1)
                .and_then(|at| roots.get(at).cloned())
                .map_or(Scope::Everything, Scope::Within);
            with(workbench, frame, |library| library.turn_to(scope));
        })
        .width(SCOPE_WIDTH)
}

fn count(library: &Library, count: usize) -> Element {
    if library.is_reading() && !library.query().is_blank() {
        return motion::swap(
            READING,
            row! {
                spinner().extent(Length::px(READING_GLYPH));
                text(tr!("ade.library.reading")).caption().muted().no_wrap();
            }
            .gap(Space::SNUG)
            .align_items(Align::Center),
        );
    }
    motion::roll(
        ("ade-library-count", count),
        text(tr!("ade.library.count", count = count as i64))
            .caption()
            .muted()
            .no_wrap(),
    )
}

fn picked(picking: &Picking, shown: &[Entry<'_>], frame: FrameId) -> (Element, Element) {
    let count = shown.iter().filter(|entry| picking.has(&entry.pin)).count();
    let all = match count == shown.len() && count > 0 {
        true => tr!("ade.library.pick-none"),
        false => tr!("ade.library.pick-all"),
    };
    let status = motion::roll(
        ("ade-library-picked", count),
        text(tr!("ade.library.picked", count = count as i64))
            .label()
            .no_wrap(),
    );
    let actions = motion::swap(
        "pick",
        row! {
            button(text(all))
                .ghost()
                .enabled(!shown.is_empty())
                .on_press(move |workbench: &mut Workbench| {
                    let listed = listed(workbench, frame);
                    with(workbench, frame, |library| {
                        if let Some(picking) = library.picking_mut() {
                            picking.pick_all(&listed);
                        }
                    });
                });
            button(text(tr!("ade.library.cancel")))
                .ghost()
                .on_press(move |workbench: &mut Workbench| {
                    with(workbench, frame, Library::end_picking);
                });
            button(text(tr!("ade.library.delete")))
                .danger()
                .enabled(count > 0)
                .on_press(move |workbench: &mut Workbench| doom_picked(workbench, frame));
        }
        .gap(Space::SNUG)
        .align_items(Align::Center),
    );
    (status, actions)
}

fn threads(
    workbench: &Workbench,
    library: &Library,
    entries: Option<&[Entry<'_>]>,
    frame: FrameId,
) -> Element {
    let Some(entries) = entries else {
        return status(READING, MaterialSymbol::FORUM, tr!("ade.library.loading"));
    };
    let is_searching = !library.query().is_blank();
    if entries.is_empty() {
        return match (is_searching, library.is_reading()) {
            (true, true) => status(READING, MaterialSymbol::SEARCH, tr!("ade.library.reading")),
            (true, false) => status(
                NOTHING,
                MaterialSymbol::SEARCH_OFF,
                tr!("ade.library.nothing"),
            ),
            (false, _) => status(NONE, MaterialSymbol::FORUM, tr!("ade.sidebar.no-threads")),
        };
    }
    let rows = list(
        entries
            .iter()
            .map(|entry| row_of_thread(workbench, library, entry, frame)),
    )
    .orders_by((library.query(), library.scope()))
    .selected(Some(library.chosen().min(entries.len() - 1)))
    .activates_on_press(true)
    .on_press(
        move |workbench: &mut Workbench, button: PointerButton, modifiers: Modifiers| {
            if button == PointerButton::Primary
                && let Some(picking) = workbench.library(frame).and_then(Library::picking)
            {
                picking.pressed_with(modifiers);
            }
            skip_view();
        },
    )
    .on_activate(move |workbench: &mut Workbench, index: usize| {
        take(workbench, frame, Some(index));
    })
    .fill();
    motion::swap(if is_searching { FOUND } else { BROWSING }, rows)
}

fn status(key: &'static str, symbol: MaterialSymbol, message: Label) -> Element {
    motion::swap(key, status_page(symbol, message).fill())
}

fn row_of_thread(
    workbench: &Workbench,
    library: &Library,
    entry: &Entry<'_>,
    frame: FrameId,
) -> ListItem {
    let Entry {
        root,
        pin,
        line,
        excerpt,
    } = entry;
    let ago = labels::time_ago(line.thread.sent_at());
    let query = library.query();
    let mut item = list_item(shelf::title(root, line.thread))
        .keyed(pin)
        .found(query.marks(line.thread.title()))
        .trailing(match library.scope() {
            Scope::Everything => Label::from(format!("{} · {ago}", name_of(root))),
            Scope::Within(_) => ago,
        });
    if let Some(picking) = library.picking() {
        item = item.check(picking.has(pin));
    }
    if !query.is_blank() {
        item = match excerpt {
            Some(excerpt) => item
                .secondary(excerpt.text().to_owned())
                .secondary_found(excerpt.marks().to_vec()),
            None => item.secondary(tr!("ade.library.in-title")),
        };
    }
    let live = workbench.live(root);
    let is_pinned = workbench.is_pinned(root, line.thread.id());
    let named: Rc<str> = line.thread.title().into();
    let menu_pin = pin.clone();
    let item = item.menu(move || {
        let mut items = vec![shelf::pinning(&menu_pin, is_pinned)];
        if live.is_some() {
            items.push(shelf::renaming(&menu_pin, frame, &named));
        }
        let doomed = menu_pin.clone();
        items.extend([
            menu_separator(),
            menu_item(tr!("ade.library.delete-one"))
                .icon(MaterialSymbol::DELETE)
                .on_press(move |workbench: &mut Workbench| {
                    with(workbench, frame, |library| {
                        library.doom([doomed.clone()]);
                    });
                }),
        ]);
        items
    });
    shelf::marked(
        item,
        line.standing,
        shelf::resting_symbol(root, line.thread),
    )
}

fn erasing(library: &Library, shown: &[Entry<'_>], frame: FrameId) -> Vec<Element> {
    let doomed = library.doomed();
    if doomed.is_empty() {
        return Vec::new();
    }
    let mut listed = shown.iter().filter(|entry| doomed.contains(&entry.pin));
    let is_working = listed.clone().any(|entry| {
        entry.line.standing >= Standing::Working || entry.line.standing == Standing::Commands
    });
    let message = match is_working {
        true => tr!("ade.library.erase-working"),
        false => tr!("ade.library.erase-body"),
    };
    let title = match listed.next().filter(|_| doomed.len() == 1) {
        Some(one) => tr!(
            "ade.library.erase-one",
            name = &shelf::title(one.root, one.line.thread).to_string()
        ),
        None => tr!("ade.library.erase-title", count = doomed.len() as i64),
    };
    confirm_prompt(
        title,
        message,
        tr!("ade.library.delete"),
        move |workbench: &mut Workbench, accepted: bool| answer(workbench, frame, accepted),
    )
    .keyed(ERASING)
    .centered_on(STAGE)
    .with_scrim()
}

fn with(workbench: &mut Workbench, frame: FrameId, act: impl FnOnce(&mut Library)) {
    match workbench.library_mut(frame) {
        Some(library) => act(library),
        None => skip_view(),
    }
}

fn doom_picked(workbench: &mut Workbench, frame: FrameId) {
    let mut doomed = listed(workbench, frame);
    with(workbench, frame, |library| {
        doomed.retain(|pin| library.picking().is_some_and(|picking| picking.has(pin)));
        library.doom(doomed);
    });
}

fn answer(workbench: &mut Workbench, frame: FrameId, accepted: bool) {
    let mut doomed = HashSet::new();
    with(workbench, frame, |library| {
        doomed = library.take_doomed();
        if accepted {
            library.end_picking();
        }
    });
    if accepted {
        workbench.delete(doomed);
    }
}

fn back_out(workbench: &mut Workbench, frame: FrameId) {
    let Some(library) = workbench.library_mut(frame) else {
        skip_view();
        return;
    };
    if library.picking().is_some() {
        library.end_picking();
    } else if !library.typed().is_empty() {
        library.typed().reset("");
        typed(workbench, frame);
    } else {
        workbench.close_library(frame);
    }
}

fn pressed(workbench: &mut Workbench, frame: FrameId, key: Key, modifiers: Modifiers) -> bool {
    if modifiers != Modifiers::NONE {
        return false;
    }
    if key == Key::Escape {
        back_out(workbench, frame);
        return true;
    }
    if !matches!(
        key,
        Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown
    ) {
        return false;
    }
    let Some(library) = workbench.library(frame) else {
        return false;
    };
    let count = entries(workbench, library).map_or(0, |entries| entries.len());
    let chosen = library.chosen().min(count.saturating_sub(1));
    let chosen = match key {
        Key::ArrowUp => stepped(chosen, -1, count),
        Key::ArrowDown => stepped(chosen, 1, count),
        Key::PageUp => paged(chosen, false, count),
        _ => paged(chosen, true, count),
    };
    with(workbench, frame, |library| library.choose(chosen));
    true
}

pub(super) fn take(workbench: &mut Workbench, frame: FrameId, at: Option<usize>) {
    let listed = listed(workbench, frame);
    let Some(library) = workbench.library_mut(frame) else {
        skip_view();
        return;
    };
    let at = at
        .unwrap_or(library.chosen())
        .min(listed.len().saturating_sub(1));
    library.choose(at);
    if let Some(picking) = library.picking_mut() {
        picking.press(&listed, at);
        return;
    }
    match listed.get(at) {
        Some(pin) => shelf::choose(workbench, frame, pin.clone()),
        None => skip_view(),
    }
}
