use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ade_config::Pin;
use ade_search::{Excerpt, Query};
use rikka_app::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Scope {
    Everything,
    Within(PathBuf),
}

impl Scope {
    pub(super) fn holds(&self, root: &Path) -> bool {
        match self {
            Scope::Everything => true,
            Scope::Within(within) => within == root,
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Picking {
    picked: HashSet<Pin>,
    anchor: Option<Pin>,
    extends: Cell<bool>,
}

impl Picking {
    pub(super) fn has(&self, pin: &Pin) -> bool {
        self.picked.contains(pin)
    }

    pub(super) fn pressed_with(&self, modifiers: Modifiers) {
        self.extends.set(modifiers.shift);
    }

    pub(super) fn press(&mut self, listed: &[Pin], at: usize) {
        let Some(pin) = listed.get(at) else {
            return;
        };
        let extends = self.extends.take();
        let anchor = self
            .anchor
            .as_ref()
            .filter(|_| extends)
            .and_then(|anchor| listed.iter().position(|pin| pin == anchor));
        match anchor {
            Some(anchor) => {
                let run = anchor.min(at)..=anchor.max(at);
                self.picked.extend(listed[run].iter().cloned());
            }
            None if self.has(pin) => {
                self.picked.remove(pin);
            }
            None => {
                self.picked.insert(pin.clone());
            }
        }
        self.anchor = Some(pin.clone());
    }

    pub(super) fn pick_all(&mut self, listed: &[Pin]) {
        match listed.iter().all(|pin| self.has(pin)) {
            true => self.picked.clear(),
            false => self.picked.extend(listed.iter().cloned()),
        }
        self.anchor = None;
    }
}

#[derive(Debug)]
pub(crate) struct Library {
    scope: Scope,
    typed: TextDocument,
    query: Query,
    excerpts: HashMap<Pin, Excerpt>,
    reads: bool,
    latest: Arc<AtomicU64>,
    chosen: usize,
    submitted: Cell<bool>,
    picking: Option<Picking>,
    doomed: HashSet<Pin>,
    trouble: Option<Arc<str>>,
}

impl Library {
    pub(crate) fn new(scope: Scope) -> Library {
        Library {
            scope,
            typed: TextDocument::new(""),
            query: Query::default(),
            excerpts: HashMap::new(),
            reads: true,
            latest: Arc::default(),
            chosen: 0,
            submitted: Cell::new(false),
            picking: None,
            doomed: HashSet::new(),
            trouble: None,
        }
    }

    pub(super) fn scope(&self) -> &Scope {
        &self.scope
    }

    pub(crate) fn turn_to(&mut self, scope: Scope) {
        self.scope = scope;
        self.chosen = 0;
    }

    pub(crate) fn leave(&mut self, root: &Path) {
        if self.scope == Scope::Within(root.to_owned()) {
            self.turn_to(Scope::Everything);
        }
    }

    pub(super) fn typed(&self) -> &TextDocument {
        &self.typed
    }

    pub(super) fn query(&self) -> &Query {
        &self.query
    }

    pub(super) fn excerpt(&self, pin: &Pin) -> Option<&Excerpt> {
        self.excerpts.get(pin)
    }

    pub(super) fn is_reading(&self) -> bool {
        self.reads
    }

    pub(crate) fn read_more(&mut self) {
        self.reads = true;
    }

    pub(super) fn typed_query(&self) -> Query {
        Query::new(&self.typed.text())
    }

    pub(super) fn submit_later(&self, submitted: bool) {
        self.submitted.set(submitted);
    }

    pub(super) fn ask(&self) -> Asked {
        let ticket = self.latest.fetch_add(1, Ordering::Relaxed) + 1;
        Asked {
            query: self.typed_query(),
            ticket,
            latest: Arc::clone(&self.latest),
        }
    }

    pub(super) fn begin(&mut self, query: Query) {
        self.answer(query, HashMap::new());
    }

    pub(super) fn answered(&mut self, query: Query, excerpts: HashMap<Pin, Excerpt>) -> bool {
        self.reads = false;
        self.answer(query, excerpts);
        self.submitted.take()
    }

    fn answer(&mut self, query: Query, excerpts: HashMap<Pin, Excerpt>) {
        if query != self.query {
            self.query = query;
            self.chosen = 0;
        }
        self.excerpts = excerpts;
    }

    pub(super) fn chosen(&self) -> usize {
        self.chosen
    }

    pub(super) fn choose(&mut self, chosen: usize) {
        self.chosen = chosen;
    }

    pub(super) fn picking(&self) -> Option<&Picking> {
        self.picking.as_ref()
    }

    pub(super) fn picking_mut(&mut self) -> Option<&mut Picking> {
        self.picking.as_mut()
    }

    pub(super) fn begin_picking(&mut self) {
        self.picking = Some(Picking::default());
    }

    pub(super) fn end_picking(&mut self) {
        self.picking = None;
    }

    pub(super) fn doomed(&self) -> &HashSet<Pin> {
        &self.doomed
    }

    pub(super) fn doom(&mut self, doomed: impl IntoIterator<Item = Pin>) {
        self.doomed = doomed.into_iter().collect();
    }

    pub(super) fn take_doomed(&mut self) -> HashSet<Pin> {
        std::mem::take(&mut self.doomed)
    }

    pub(super) fn trouble(&self) -> Option<&Arc<str>> {
        self.trouble.as_ref()
    }

    pub(crate) fn report(&mut self, trouble: Arc<str>) {
        self.trouble = Some(trouble);
    }

    pub(super) fn dismiss_trouble(&mut self) {
        self.trouble = None;
    }
}

pub(super) struct Asked {
    pub(super) query: Query,
    ticket: u64,
    latest: Arc<AtomicU64>,
}

impl Asked {
    pub(super) fn is_outdated(&self) -> bool {
        self.latest.load(Ordering::Relaxed) != self.ticket
    }
}
