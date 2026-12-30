use std::path::Path;

use ade_config::Pin;
use ade_search::Excerpt;
use ade_thread::Summary;

use crate::project::library::state::Library;
use crate::project::realm::chat_root;
use crate::project::shelf;
use crate::project::sidebar::Line;
use crate::workbench::{FrameId, Workbench};

pub(super) struct Entry<'a> {
    pub(super) root: &'a Path,
    pub(super) pin: Pin,
    pub(super) line: Line<'a>,
    pub(super) excerpt: Option<&'a Excerpt>,
}

pub(super) fn roots(workbench: &Workbench) -> impl Iterator<Item = &Path> {
    chat_root()
        .into_iter()
        .chain(workbench.shelf().iter().map(|root| root.as_path()))
}

pub(super) fn entries<'a>(
    workbench: &'a Workbench,
    library: &'a Library,
) -> Option<Vec<Entry<'a>>> {
    let mut is_listed = false;
    let mut entries: Vec<Entry<'a>> = Vec::new();
    for root in roots(workbench).filter(|root| library.scope().holds(root)) {
        let Some(lines) = shelf::lines(workbench, root) else {
            continue;
        };
        is_listed = true;
        entries.extend(lines.into_iter().map(|line| {
            let pin = shelf::pin_of(root, line.thread);
            Entry {
                root,
                excerpt: library.excerpt(&pin),
                pin,
                line,
            }
        }));
    }
    if !is_listed {
        return None;
    }
    entries.sort_by(|one, other| Summary::listing_order(one.line.thread, other.line.thread));
    let query = library.query();
    if query.is_blank() {
        return Some(entries);
    }
    let (mut found, spoken): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .partition(|entry| query.is_in(entry.line.thread.title()));
    found.extend(spoken.into_iter().filter(|entry| entry.excerpt.is_some()));
    Some(found)
}

pub(super) fn listed(workbench: &Workbench, frame: FrameId) -> Vec<Pin> {
    workbench
        .library(frame)
        .and_then(|library| entries(workbench, library))
        .unwrap_or_default()
        .into_iter()
        .map(|entry| entry.pin)
        .collect()
}
