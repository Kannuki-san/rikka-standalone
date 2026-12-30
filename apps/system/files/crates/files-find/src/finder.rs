use std::sync::Arc;

use files_core::Location;

use crate::query::{Hit, Query};
use crate::search::{Completion, Search, start};

const BATCH: usize = 32;

/// Names one search of a [`Finder`], so what an earlier one found is never taken for the current.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Round(u64);

/// What a running search tells its [`Finder`]; hand it to [`Finder::hear`].
#[derive(Debug)]
pub struct Report {
    round: Round,
    event: Event,
}

#[derive(Debug)]
enum Event {
    Found(Location),
    Over(Completion),
}

/// Findings that are ready to be shown.
#[derive(Debug)]
pub struct Batch {
    pub round: Round,
    pub found: Vec<Location>,
    pub completion: Option<Completion>,
}

/// Runs one search at a time and gathers what it finds into batches.
#[derive(Debug, Default)]
pub struct Finder {
    search: Option<Search>,
    round: Round,
    pending: Vec<Location>,
    count: usize,
    running: bool,
}

impl Finder {
    /// Replaces the current search, answering whether `query` asks for anything.
    pub fn start(
        &mut self,
        at: &Location,
        query: &Query,
        report: impl Fn(Report) + Send + Sync + 'static,
    ) -> bool {
        self.stop();
        if query.is_empty() {
            return false;
        }
        let round = self.round;
        let found = Arc::new(report);
        let over = Arc::clone(&found);
        self.running = true;
        self.search = Some(start(
            at,
            query,
            Arc::new(move |hit: Hit| {
                found(Report {
                    round,
                    event: Event::Found(hit.at),
                });
            }),
            Arc::new(move |completion| {
                over(Report {
                    round,
                    event: Event::Over(completion),
                });
            }),
        ));
        true
    }

    pub fn stop(&mut self) {
        self.search = None;
        self.round.0 += 1;
        self.pending.clear();
        self.count = 0;
        self.running = false;
    }

    /// Takes a report in and answers with the findings to show now, ignoring earlier searches.
    pub fn hear(&mut self, report: Report) -> Option<Batch> {
        if !self.is_current(report.round) {
            return None;
        }
        let completion = match report.event {
            Event::Found(at) => {
                self.pending.push(at);
                self.count += 1;
                None
            }
            Event::Over(completion) => {
                self.running = false;
                Some(completion)
            }
        };
        let due = completion.is_some() || self.pending.len() >= BATCH;
        due.then(|| Batch {
            round: self.round,
            found: std::mem::take(&mut self.pending),
            completion,
        })
    }

    #[must_use]
    pub fn round(&self) -> Round {
        self.round
    }

    #[must_use]
    pub fn is_current(&self, round: Round) -> bool {
        self.is_active() && self.round == round
    }

    /// Whether a search was started and not stopped since, finished or not.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.search.is_some()
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// How much the current search has found so far.
    #[must_use]
    pub fn count(&self) -> usize {
        self.count
    }
}
