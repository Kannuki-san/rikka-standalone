use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use ade_config::Pin;
use ade_search::{Excerpt, Query, Subject};
use rikka_app::prelude::*;

use crate::project::library::entries::roots;
use crate::project::library::view::take;
use crate::project::realm::Realm;
use crate::project::shelf;
use crate::workbench::{FrameId, Workbench};

const SEARCH: &str = "ade-library-search";

struct Answer {
    query: Query,
    excerpts: HashMap<Pin, Excerpt>,
}

pub(crate) fn search(workbench: &Workbench, frame: FrameId) {
    let Some(library) = workbench.library(frame) else {
        return;
    };
    let asked = library.ask();
    let (pins, subjects) = subjects(workbench);
    let index = workbench.index();
    unscoped(|| {
        spawn_blocking_keyed(
            (SEARCH, frame),
            move || {
                let mut index = index.lock();
                if asked.is_outdated() {
                    return None;
                }
                let found = index.search(subjects, &asked.query);
                Some(Answer {
                    query: asked.query,
                    excerpts: pins
                        .into_iter()
                        .zip(found)
                        .filter_map(|(pin, excerpt)| Some((pin, excerpt?)))
                        .collect(),
                })
            },
            move |workbench: &mut Workbench, answer: Option<Answer>| {
                answered(workbench, frame, answer);
            },
        );
    });
}

fn answered(workbench: &mut Workbench, frame: FrameId, answer: Option<Answer>) {
    let Some(Answer { query, excerpts }) = answer.filter(|_| workbench.library(frame).is_some())
    else {
        skip_view();
        return;
    };
    let is_submitted = workbench
        .library_mut(frame)
        .is_some_and(|library| library.answered(query, excerpts));
    if is_submitted {
        take(workbench, frame, None);
    }
}

pub(super) fn submit(workbench: &mut Workbench, frame: FrameId) {
    match workbench.library(frame) {
        Some(library) if library.typed_query() != *library.query() => {
            library.submit_later(true);
            skip_view();
        }
        _ => take(workbench, frame, None),
    }
}

pub(super) fn typed(workbench: &mut Workbench, frame: FrameId) {
    search(workbench, frame);
    let Some(library) = workbench.library(frame) else {
        skip_view();
        return;
    };
    library.submit_later(false);
    let query = library.typed_query();
    if !query.is_blank() && !library.is_reading() {
        skip_view();
        return;
    }
    if let Some(library) = workbench.library_mut(frame) {
        library.begin(query);
    }
}

fn subjects(workbench: &Workbench) -> (Vec<Pin>, Vec<Subject>) {
    roots(workbench)
        .filter_map(|root| {
            let store: Arc<Path> = Realm::of(root).store(root)?.into();
            Some((root, store, shelf::lines(workbench, root)?))
        })
        .flat_map(|(root, store, lines)| {
            lines.into_iter().map(move |line| {
                (
                    shelf::pin_of(root, line.thread),
                    Subject {
                        store: Arc::clone(&store),
                        thread: line.thread.id().to_owned(),
                        title: line.thread.title().to_owned(),
                    },
                )
            })
        })
        .unzip()
}
