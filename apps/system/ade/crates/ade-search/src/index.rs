use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use ade_thread::Script;
use rikka_parallel::Parallel;

use crate::excerpt::Excerpt;
use crate::folding::{folded, source_at};
use crate::query::Query;

/// A thread to look in: the folder its store keeps threads in, its id there and its title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subject {
    pub store: Arc<Path>,
    pub thread: String,
    pub title: String,
}

/// What was said in every thread, held in memory and read on from the journals at each search.
#[derive(Debug, Default)]
pub struct Index {
    texts: HashMap<(Arc<Path>, String), Text>,
}

impl Index {
    /// Looks for a message in each of `subjects` that has every word of `query` its title lacks,
    /// and prefers the newest one that has them all. The answers are in the order of `subjects`.
    ///
    /// Whatever is not among `subjects` is forgotten.
    pub fn search(&mut self, subjects: Vec<Subject>, query: &Query) -> Vec<Option<Excerpt>> {
        let work: Vec<_> = subjects
            .into_iter()
            .map(
                |Subject {
                     store,
                     thread,
                     title,
                 }| {
                    let key = (store, thread);
                    let text = self.texts.remove(&key);
                    (key, title, text)
                },
            )
            .collect();
        let done = Parallel::new().map(work, |(key, title, text)| {
            let mut text = text.unwrap_or_else(|| Text::new(&key.0, &key.1));
            text.refresh();
            let found = text.find(query, &title);
            (key, text, found)
        });
        self.texts.clear();
        done.into_iter()
            .map(|(key, text, found)| {
                self.texts.insert(key, text);
                found
            })
            .collect()
    }
}

#[derive(Debug)]
struct Text {
    script: Script,
    folded: Vec<String>,
}

impl Text {
    fn new(store: &Path, thread: &str) -> Text {
        Text {
            script: Script::of(store, thread),
            folded: Vec::new(),
        }
    }

    fn refresh(&mut self) {
        let kept = self.script.refresh().unwrap_or_else(|error| {
            tracing::warn!(%error, "failed to read a thread to search in");
            0
        });
        self.folded.truncate(kept);
        let more = self.script.spoken()[kept..].iter();
        self.folded.extend(more.map(|text| folded(text)));
    }

    fn find(&self, query: &Query, title: &str) -> Option<Excerpt> {
        if query.is_blank() {
            return None;
        }
        let missing = query.missing_from(title);
        let newest = |query: &Query| {
            self.folded
                .iter()
                .rposition(|message| query.is_in_folded(message))
        };
        let at = newest(query).or_else(|| match missing.is_blank() || missing == *query {
            true => None,
            false => newest(&missing),
        })?;
        let message = &self.script.spoken()[at];
        let found = source_at(message, query.first_in_folded(&self.folded[at]));
        Some(Excerpt::around(message, found, query))
    }
}
