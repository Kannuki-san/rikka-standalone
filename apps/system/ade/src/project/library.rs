use std::path::{Path, PathBuf};

use ade_shelf::matching;
use rikka_app::prelude::*;
use rikka_widgets::column;

use crate::hint::hint;
use crate::labels;
use crate::project::palette::WIDTH;
use crate::project::realm::name_of;
use crate::project::shelf;
use crate::project::sidebar::Line;
use crate::project::stepping::{paged, stepped};
use crate::workbench::{FrameId, Workbench};

const HEIGHT: f32 = 400.0;
const LIST: &str = "ade-library-list";
const NOTHING: &str = "ade-library-nothing";
const READING: &str = "ade-library-reading";

#[derive(Debug)]
pub(crate) struct Library {
    root: PathBuf,
    query: TextDocument,
    chosen: usize,
}

impl Library {
    pub(crate) fn new(root: PathBuf) -> Library {
        Library {
            root,
            query: TextDocument::new(""),
            chosen: 0,
        }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
}

pub(super) fn view(workbench: &Workbench, library: &Library, frame: FrameId) -> Element {
    popover(
        column! {
            text_field(&library.query)
                .placeholder(tr!("ade.library.search", project = &name_of(&library.root)))
                .autofocus(true)
                .claims_focus(true)
                .on_change(move |workbench: &mut Workbench| {
                    if let Some(library) = workbench.library_mut(frame) {
                        library.chosen = 0;
                    }
                })
                .on_submit(move |workbench: &mut Workbench| take(workbench, frame, None))
                .on_key(move |workbench: &mut Workbench, key: Key, modifiers: Modifiers| {
                    pressed(workbench, frame, key, modifiers)
                })
                .fill_width();
            container(threads(workbench, library, frame)).height(HEIGHT).fill_width();
        }
        .gap(Space::SNUG)
        .width(WIDTH),
    )
    .on_dismiss(move |workbench: &mut Workbench| workbench.close_library(frame))
    .any()
}

fn threads(workbench: &Workbench, library: &Library, frame: FrameId) -> Element {
    let Some(found) = found(workbench, library) else {
        return motion::swap(READING, hint(tr!("ade.sidebar.reading")));
    };
    if found.is_empty() {
        return motion::swap(NOTHING, hint(tr!("ade.library.nothing")));
    }
    motion::swap(
        LIST,
        list(found.iter().map(|line| row(&library.root, line)))
            .rearrange(Rearrange::Glide)
            .selected(Some(library.chosen))
            .activates_on_press(true)
            .on_activate(move |workbench: &mut Workbench, index: usize| {
                take(workbench, frame, Some(index));
            })
            .fill(),
    )
}

fn row(root: &Path, line: &Line<'_>) -> ListItem {
    let item = list_item(shelf::title(root, line.thread))
        .keyed(line.thread.id())
        .trailing(labels::time_ago(line.thread.sent_at()));
    shelf::marked(
        item,
        line.standing,
        shelf::resting_symbol(root, line.thread),
    )
}

fn found<'a>(workbench: &'a Workbench, library: &Library) -> Option<Vec<Line<'a>>> {
    let lines = shelf::lines(workbench, &library.root)?;
    let titles = lines.iter().map(|line| line.thread.title());
    let rows = matching(titles, &library.query.text());
    Some(rows.into_iter().map(|row| lines[row]).collect())
}

fn pressed(workbench: &mut Workbench, frame: FrameId, key: Key, modifiers: Modifiers) -> bool {
    if modifiers != Modifiers::NONE {
        return false;
    }
    let Some(library) = workbench.library(frame) else {
        return false;
    };
    let count = found(workbench, library).map_or(0, |found| found.len());
    let chosen = match key {
        Key::ArrowUp => stepped(library.chosen, -1, count),
        Key::ArrowDown => stepped(library.chosen, 1, count),
        Key::PageUp => paged(library.chosen, false, count),
        Key::PageDown => paged(library.chosen, true, count),
        Key::Escape => {
            workbench.close_library(frame);
            return true;
        }
        _ => return false,
    };
    if let Some(library) = workbench.library_mut(frame) {
        library.chosen = chosen;
    }
    true
}

fn take(workbench: &mut Workbench, frame: FrameId, at: Option<usize>) {
    let pin = workbench.library(frame).and_then(|library| {
        let found = found(workbench, library)?;
        let line = found.get(at.unwrap_or(library.chosen))?;
        Some(shelf::pin_of(&library.root, line.thread))
    });
    let Some(pin) = pin else {
        skip_view();
        return;
    };
    workbench.close_library(frame);
    shelf::choose(workbench, frame, pin);
}
