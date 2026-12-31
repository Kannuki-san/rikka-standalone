use std::cell::{Cell, RefCell};
use std::rc::Rc;

use files_core::Location;
use files_drives::VolumeId;
use files_vfs::{Operation, Outcome, Question, Snapshot};
use files_wallpaper::Library;
use rikka_app::prelude::*;
use rikka_file_operations::Resolution;
use rikka_widgets::Flex;

use crate::browsing::commands::Elevating;
use crate::browsing::undo::Journal;
use crate::wording;

const UPDATES: &str = "files-job-updates";
const MEASURED: &str = "files-job-measured";
const UNMEASURED: &str = "files-job-unmeasured";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Showing {
    pub(crate) measured: bool,
    pub(crate) question: Option<Question>,
}

impl Showing {
    fn from_snapshot(snapshot: &Snapshot) -> Self {
        Self {
            measured: snapshot.progress.fraction().is_some(),
            question: snapshot.question.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asking {
    Volume { id: VolumeId, name: String },
    Browse { tab: u64, archive: Location },
    Extract { archive: Location, beside: Location },
}

impl Asking {
    pub(crate) fn name(&self) -> String {
        match self {
            Self::Volume { name, .. } => name.clone(),
            Self::Browse { archive, .. } | Self::Extract { archive, .. } => archive.name(),
        }
    }

    pub(crate) fn is_volume(&self) -> bool {
        matches!(self, Self::Volume { .. })
    }
}

#[derive(Debug, Default)]
pub(crate) enum After {
    #[default]
    Nothing,
    Retry(Asking),
    Journal(Journal, Option<Elevating>),
    ShowWallpaper(Library),
}

#[derive(Debug)]
pub(crate) struct Finished {
    pub(crate) outcome: Outcome,
    pub(crate) after: After,
}

struct Running {
    id: u64,
    operation: Operation,
    after: After,
}

#[derive(State)]
pub(crate) struct Jobs {
    showing: Tracked<Option<Showing>>,
    #[untracked]
    running: Vec<Running>,
    #[untracked]
    started: u64,
    #[untracked]
    filled: Rc<Cell<f32>>,
    #[untracked]
    filling: Watchers,
    #[untracked]
    counted: Rc<RefCell<String>>,
    #[untracked]
    counting: Watchers,
    #[untracked]
    finished: Handler<(Finished,)>,
}

impl Jobs {
    pub(crate) fn new<M>(finished: impl IntoHandler<(Finished,), (), M>) -> Self {
        Self {
            showing: Tracked::new(None),
            running: Vec::new(),
            started: 0,
            filled: Rc::default(),
            filling: Watchers::new(),
            counted: Rc::default(),
            counting: Watchers::new(),
            finished: finished.into_handler(),
        }
    }

    pub(crate) fn run(&mut self, operation: Operation, after: After) {
        self.started += 1;
        let id = self.started;
        let finished = self.finished.clone();
        stream_keyed(
            (UPDATES, id),
            operation.updates(),
            Handler::relaying(move |reach, (snapshot,)| {
                let done = reach.get::<Jobs>()?.apply(id, snapshot)?;
                finished.call(reach, (done,))
            }),
        );
        self.running.push(Running {
            id,
            operation,
            after,
        });
        motion::reshape();
        self.show();
    }

    fn shown(&self) -> Option<(&Running, Snapshot)> {
        let newest = self.running.last()?;
        self.running
            .iter()
            .map(|running| (running, running.operation.snapshot()))
            .find(|(_, snapshot)| snapshot.question.is_some())
            .or_else(|| Some((newest, newest.operation.snapshot())))
    }

    fn show(&mut self) {
        let Some((running, snapshot)) = self.shown() else {
            self.showing.set(None);
            return;
        };
        let filled = snapshot.progress.fraction().unwrap_or_default();
        let status = wording::job_status(
            running.operation.kind(),
            &snapshot.progress,
            self.running.len() - 1,
        );
        if self.filled.replace(filled) != filled {
            self.filling.repaint();
        }
        if *self.counted.borrow() != status {
            *self.counted.borrow_mut() = status;
            self.counting.rebuild();
        }
        self.showing.set(Some(Showing::from_snapshot(&snapshot)));
    }

    pub(crate) fn showing(&self) -> Option<&Showing> {
        self.showing.as_ref()
    }

    pub(crate) fn resolve(&mut self, resolution: Resolution, remember: bool) {
        if let Some((running, _)) = self.shown() {
            running.operation.resolve(resolution, remember);
        }
    }

    pub(crate) fn cancel(&mut self) {
        if let Some((running, _)) = self.shown() {
            running.operation.cancel();
        }
    }

    pub(crate) fn cancel_all(&mut self) {
        for running in &self.running {
            running.operation.cancel();
        }
    }

    fn apply(&mut self, id: u64, snapshot: Snapshot) -> Option<Finished> {
        let Some(outcome) = snapshot.outcome else {
            self.show();
            return None;
        };
        let at = self.running.iter().position(|running| running.id == id)?;
        let Running { after, .. } = self.running.remove(at);
        motion::reshape();
        self.show();
        Some(Finished { outcome, after })
    }
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jobs")
            .field("showing", &self.showing)
            .field("running", &self.running.len())
            .finish_non_exhaustive()
    }
}

pub(crate) fn line(jobs: &Jobs) -> Flex {
    let filled = Rc::clone(&jobs.filled);
    let counted = Rc::clone(&jobs.counted);
    let measured = jobs.showing().is_some_and(|showing| showing.measured);
    row! {
        live(&jobs.counting, move || text(counted.borrow().clone()).caption());
        match measured {
            true => motion::swap(
                MEASURED,
                live_progress(&jobs.filling, move || filled.get()).width(160.0),
            ),
            false => motion::swap(UNMEASURED, spinner().extent(Length::px(14.0))),
        }
        button(text(tr!("files.job.cancel")).caption())
            .ghost()
            .small()
            .on_press(Jobs::cancel);
    }
}
