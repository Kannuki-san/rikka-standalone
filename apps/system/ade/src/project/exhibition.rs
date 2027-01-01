use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use ade_browser::Browser;
use ade_computer::{Computer, Event};
use ade_stage::{OpenedApp, Stage};
use rikka_app::prelude::*;
use rikka_types::Modifiers;

use crate::project::act::{dispose, given};
use crate::project::browsing::Browsing;
use crate::project::handle::ProjectHandle;
use crate::project::machine::Machine;
use crate::project::machine_input::MachineInput;
use crate::project::screens::{Exhibit, Lineup};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ExhibitionId(u64);

pub(crate) struct Exhibition {
    id: ExhibitionId,
    thread: String,
    source: Weak<dyn ade_tools::Machine>,
    machine: Tracked<Machine>,
    apps: Tracked<Vec<OpenedApp>>,
    browsing: Tracked<Browsing>,
    exhibits: Tracked<Vec<Exhibit>>,
    joining: bool,
    pending_input: VecDeque<MachineInput>,
    driving: bool,
}

impl Exhibition {
    pub(crate) fn new(thread: &str) -> Exhibition {
        Exhibition {
            id: ExhibitionId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
            thread: thread.to_owned(),
            source: Weak::<Stage>::new(),
            machine: Tracked::default(),
            apps: Tracked::default(),
            browsing: Tracked::default(),
            exhibits: Tracked::default(),
            joining: false,
            pending_input: VecDeque::new(),
            driving: false,
        }
    }

    pub(crate) fn follow(&mut self, source: &Arc<dyn ade_tools::Machine>, handle: &ProjectHandle) {
        self.source = Arc::downgrade(source);
        self.pending_input.clear();
        let Some(stage) = Stage::of(&**source) else {
            return;
        };
        let id = self.id;
        let (notify, thread) = (handle.clone(), self.thread.clone());
        stage.apps().watch(move || {
            let thread = thread.clone();
            notify.say(move |project| project.exhibited(&thread, id, Exhibition::staged));
        });
        *self.apps = stage.apps().opened();

        if let Some(browser) = stage.browser() {
            let (notify, thread) = (handle.clone(), self.thread.clone());
            browser.watch(move || {
                let thread = thread.clone();
                notify.say(move |project| project.exhibited(&thread, id, Exhibition::browsed));
            });
            self.browsing.open(browser);
        }

        if let Some(computer) = stage.computer() {
            self.follow_computer(computer.clone(), handle);
        }
        self.line_up();
    }

    fn follow_computer(&mut self, computer: Computer, handle: &ProjectHandle) {
        let id = self.id;
        let canvas = self.machine.canvas();
        let (notify, thread) = (handle.clone(), self.thread.clone());
        let follow = move |screen| {
            let change: fn(&mut Machine) = match screen {
                Event::Frame(frame) => match canvas.show(frame) {
                    true => Machine::light,
                    false => return,
                },
                Event::Status(standing) => {
                    let thread = thread.clone();
                    notify.say(move |project| {
                        project.exhibited(&thread, id, |exhibition| {
                            exhibition.machine.stands(standing);
                        });
                    });
                    return;
                }
                Event::Disconnected => Machine::lost,
            };
            let thread = thread.clone();
            notify.say(move |project| {
                project.exhibited(&thread, id, |exhibition| change(&mut exhibition.machine));
            });
        };
        self.joining = true;
        let thread = self.thread.clone();
        spawn_blocking(
            move || computer.watch(follow),
            given(move |project, (): ()| {
                project.exhibited(&thread, id, |exhibition| exhibition.joining = false);
            }),
        );
    }

    pub(crate) fn id(&self) -> ExhibitionId {
        self.id
    }

    pub(crate) fn shows(&self, source: &Weak<dyn ade_tools::Machine>) -> bool {
        Weak::ptr_eq(&self.source, source)
    }

    pub(crate) fn machine(&self) -> &Machine {
        &self.machine
    }

    pub(crate) fn app(&self, id: u64) -> Option<&OpenedApp> {
        self.apps.iter().find(|app| app.id == id)
    }

    pub(crate) fn browsing(&self) -> &Browsing {
        &self.browsing
    }

    pub(crate) fn exhibits(&self) -> &[Exhibit] {
        &self.exhibits
    }

    pub(crate) fn line_up(&mut self) -> Option<Lineup> {
        let present: Vec<Exhibit> = self
            .apps
            .iter()
            .map(|app| Exhibit::App(app.id))
            .chain(self.browsing.is_shown().then_some(Exhibit::Browser))
            .chain(self.machine.is_shown().then_some(Exhibit::Computer))
            .collect();
        let mut exhibits = self.exhibits.to_vec();
        exhibits.retain(|exhibit| present.contains(exhibit));
        let kept = exhibits.len();
        for exhibit in present {
            if !exhibits.contains(&exhibit) {
                exhibits.push(exhibit);
            }
        }
        if *self.exhibits == exhibits {
            return None;
        }
        let newest = exhibits[kept..].last().copied().filter(|_| !self.joining);
        *self.exhibits = exhibits.clone();
        Some(Lineup { exhibits, newest })
    }

    pub(crate) fn with_stage<T>(&self, read: impl FnOnce(&Stage) -> T) -> Option<T> {
        let source = self.source.upgrade()?;
        let found = Stage::of(&*source).map(read);
        dispose(source);
        found
    }

    pub(crate) fn work(&self, work: impl FnOnce(&Stage) + Send + 'static) {
        let Some(source) = self.source.upgrade() else {
            return;
        };
        spawn_blocking(
            move || {
                if let Some(stage) = Stage::of(&*source) {
                    work(stage);
                }
            },
            |(): ()| skip_view(),
        );
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.driving || self.with_stage(Stage::is_open).unwrap_or_default()
    }

    pub(crate) fn close(&self, exhibit: Exhibit) {
        self.work(move |stage| match exhibit {
            Exhibit::Computer => {
                if let Some(computer) = stage.computer() {
                    computer.close();
                }
            }
            Exhibit::Browser => {
                if let Some(browser) = stage.browser() {
                    browser.close_all();
                }
            }
            Exhibit::App(id) => stage.apps().close(id),
        });
    }

    fn staged(&mut self) {
        if let Some(opened) = self.with_stage(|stage| stage.apps().opened()) {
            *self.apps = opened;
        }
    }

    fn browsed(&mut self) {
        let tabs = self.with_stage(|stage| stage.browser().map(Browser::tabs));
        match tabs.flatten() {
            Some(tabs) if self.browsing.shows(&tabs) => skip_view(),
            Some(tabs) => self.browsing.follow(tabs),
            None => {}
        }
    }

    pub(crate) fn queue_input(&mut self, input: MachineInput) {
        self.pending_input.push_back(input);
        self.drive();
    }

    fn drove(&mut self) {
        self.driving = false;
        self.drive();
    }

    fn drive(&mut self) {
        if self.driving || self.pending_input.is_empty() {
            skip_view();
            return;
        }

        let computer = self.with_stage(|stage| stage.computer().cloned());
        let Some(computer) = computer.flatten() else {
            self.pending_input.clear();
            skip_view();
            return;
        };
        self.driving = true;
        let pending_input = std::mem::take(&mut self.pending_input);
        let (thread, id) = (self.thread.clone(), self.id);
        spawn_blocking(
            move || {
                for input in &pending_input {
                    apply_input(&computer, input);
                }
            },
            given(move |project, (): ()| project.exhibited(&thread, id, Exhibition::drove)),
        );
    }
}

fn apply_input(computer: &Computer, input: &MachineInput) {
    match input.touch() {
        Some(touch) => computer.turns().person(touch),
        None if computer.turns().is_agents() => return,
        None => {}
    }
    let done = match input {
        MachineInput::PointerMove(x, y) => computer.move_to(*x, *y),
        MachineInput::PointerPress {
            button,
            at,
            modifiers,
        } => computer
            .hold_modifiers(*modifiers)
            .and_then(|()| computer.press(*button, Some(*at))),
        MachineInput::PointerRelease { button, at } => computer
            .release(*button, Some(*at))
            .and_then(|()| computer.hold_modifiers(Modifiers::NONE)),
        MachineInput::Scroll { at, across, down } => {
            computer.scroll(*across, *down, Modifiers::NONE, Some(*at))
        }
        MachineInput::Key(chord) => computer.key(*chord),
        MachineInput::Text(text) => computer.type_text(text),
    };
    if let Err(error) = done {
        tracing::debug!(%error, "computer action failed");
    }
}

impl std::fmt::Debug for Exhibition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Exhibition")
            .field("id", &self.id)
            .field("exhibits", &*self.exhibits)
            .finish_non_exhaustive()
    }
}
