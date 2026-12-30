use std::path::{Path, PathBuf};
use std::sync::Arc;

use ade_chat::{Attached, Builtin, Gathered, Picking, gather, invoked, mentioned, needs_mcp};
use ade_thread::{Ask, Attachment, ConnectedModel, DeskEvent, Reply, RunOutcome, Thread};
use rikka_app::prelude::*;
use rikka_llm::Effort;
use rikka_llm_accounts::{AccountId, Selection};

use crate::labels;
use crate::project::act::{dispose, given_with_setup};
use crate::project::agent_folder;
use crate::project::attaching;
use crate::project::catalogs::Catalogs;
use crate::project::chat::AdeChat;
use crate::project::machine_input::MachineInput;
use crate::project::realm::{Realm, chat_folder, remove_folder};
use crate::project::runner::{Fitted, Runner};
use crate::project::workspace::Workspace;
use crate::setup::Setup;

use super::Project;

struct Collected {
    thread: String,
    root: PathBuf,
    ask: Ask,
    catalogs: Option<Catalogs>,
    mentioned: Attached,
}

pub(super) enum StartError {
    Silent,
    Message(Arc<str>),
}

fn unready(error: &ade_thread::Error) -> Arc<str> {
    tr!("ade.chat.unready", reason = &error.to_string()).into()
}

impl Project {
    pub(in crate::project) fn watch_agent(&mut self, job: u64) {
        self.put_away();
        if let Some(runner) = self.runner_mut() {
            runner.watch_agent(job);
        }
    }

    pub(in crate::project) fn watch_main(&mut self) {
        if let Some(runner) = self.runner_mut() {
            runner.watch_main();
        }
    }

    pub(crate) fn agent_said(&mut self, thread: &str) {
        if !self.agent_streamed(thread) {
            self.settle();
        }
    }

    fn agent_streamed(&mut self, thread: &str) -> bool {
        if *self.open != thread {
            skip_view();
            return true;
        }
        let Some(hand) = self.runner().and_then(Runner::hand) else {
            return false;
        };
        if !self.transcript.grow(Some(hand.thread()), hand.answer()) {
            return false;
        }
        skip_view();
        true
    }

    pub(in crate::project) fn stop_job(&mut self, id: u64) {
        if let Some(runner) = self.runner() {
            runner.stop_job(id);
        }
        skip_view();
    }

    pub(in crate::project) fn desk_event(&mut self, thread: &str, event: DeskEvent) {
        let working = self.is_working(thread);
        let Some(runner) = self.runners.get_mut(thread) else {
            skip_view();
            return;
        };
        let moved = event == DeskEvent::JobsMoved;
        runner.heard(event);
        if moved && runner.is_woken() {
            let thread = thread.to_owned();
            self.handle
                .say_with_setup(move |project, setup| project.woke(&thread, setup));
        }
        self.concluded(thread, working);
        if moved {
            self.release_idle();
        }
    }

    pub(in crate::project) fn stop(&mut self) {
        let Some(runner) = self.runner_mut() else {
            return;
        };
        if let Some(job) = runner.watching()
            && runner.asking().is_none()
        {
            runner.stop_job(job);
            skip_view();
            return;
        }
        let unheard = runner.stop();
        self.redraft(unheard);
    }

    pub(in crate::project) fn pick_option(&mut self, option: usize) {
        if let Some(runner) = self.runner_mut() {
            runner.choose(option);
        }
    }

    pub(in crate::project) fn wrote(&mut self) {
        if let Some(runner) = self.runner_mut() {
            runner.wrote();
        }
    }

    pub(in crate::project) fn back(&mut self) {
        if let Some(runner) = self.runner_mut() {
            runner.back();
        }
    }

    pub(in crate::project) fn ahead(&mut self) {
        if let Some(runner) = self.runner_mut() {
            runner.ahead();
        }
    }

    pub(in crate::project) fn reveal(&mut self, at: usize) {
        if let Some(runner) = self.runner_mut() {
            runner.reveal(at);
        }
    }

    pub(in crate::project) fn typed(&mut self) {
        if let Some(runner) = self.runner_mut() {
            runner.typed();
        }
    }

    pub(in crate::project) fn give(&mut self) {
        if let Some(runner) = self.runner_mut() {
            runner.give();
        }
    }

    pub(in crate::project) fn decline(&mut self) {
        if let Some(runner) = self.runner_mut() {
            runner.decline();
        }
    }

    pub(in crate::project) fn remember_password(&mut self, remember: bool) {
        if let Some(runner) = self.runner_mut() {
            runner.remember_password(remember);
        }
    }

    pub(in crate::project) fn forward_input(&mut self, input: MachineInput) {
        match self.runner_mut() {
            Some(runner) => runner.queue_input(input),
            None => skip_view(),
        }
    }

    pub(in crate::project) fn with_runner(&mut self, thread: &str, act: impl FnOnce(&mut Runner)) {
        match self.runners.get_mut(thread) {
            Some(runner) => act(runner),
            None => skip_view(),
        }
    }

    pub(in crate::project) fn model(&mut self, account: AccountId, model: &str, setup: &mut Setup) {
        let effort = self
            .thread()
            .and_then(Thread::selection)
            .map_or(setup.llm.effort(), Selection::effort);
        let selection = Selection::new(account, model, effort);
        setup.llm.select(&selection);
        self.select(selection);
        self.picking.set(Picking::new(false));
        self.error_message.set(None);
    }

    pub(in crate::project) fn effort(&mut self, effort: Effort, setup: &mut Setup) {
        if let Some(selection) = self.selection_in(&setup.llm) {
            self.select(Selection::new(
                selection.account(),
                selection.model(),
                effort,
            ));
        }
        setup.llm.set_effort(effort);
    }

    pub(in crate::project) fn picking(&mut self, open: bool) {
        self.picking.set(Picking::new(open));
    }

    pub(in crate::project) fn browse_models(&mut self, account: AccountId) {
        self.picking.browse(account);
    }

    pub(in crate::project) fn point_at_model(&mut self, model: String) {
        self.picking.point_at(model);
    }

    pub(super) fn settle_selection(&mut self, id: &str, setup: &Setup) {
        let Some(thread) = self.thread_of(id) else {
            return;
        };
        if thread.selection().is_some() {
            return;
        }
        let Some(selection) = self
            .threads
            .summary(id)
            .and_then(|summary| summary.selection_in(&setup.llm))
        else {
            return;
        };
        if let Some(thread) = self.thread_mut_of(id) {
            thread.select(selection);
        }
        self.keep(id);
    }

    pub(in crate::project) fn send(&mut self, setup: &mut Setup) {
        if *self.sending || self.watching().is_some() {
            return;
        }
        self.offers.dismiss();

        let text = self.draft.text();
        if let Some(invoked) = invoked(&text)
            && let Some(builtin) = Builtin::named(invoked.name())
        {
            if self.is_running() {
                let message = tr!("ade.chat.busy", command = invoked.name());
                self.report_error(message.into(), None);
                return;
            }
            match builtin {
                Builtin::Compact => self.compact(setup, invoked.arguments()),
            }
            return;
        }

        let ask = self.expanding(text.trim().to_owned());
        if ask.sent_text().trim().is_empty() && self.attached.is_empty() {
            return;
        }

        if needs_mcp(&self.hub, &ask) {
            self.sending.set(true);
            let hub = self.hub.clone();
            let thread = self.open.to_string();
            spawn(
                async move { gather::<AdeChat>(&hub, ask).await },
                given_with_setup(move |project, setup, gathered: Result<Gathered, String>| {
                    project.fetched(&thread, gathered, setup);
                }),
            );
            return;
        }
        let mentions = self.named_paths(mentioned(ask.sent_text()));
        if mentions.is_empty() && self.is_running() {
            self.ask(setup, ask, Vec::new());
            return;
        }
        self.collect(ask, Attached::default(), mentions);
    }

    fn fetched(&mut self, thread: &str, gathered: Result<Gathered, String>, setup: &mut Setup) {
        if self.abandoned_sending(thread) {
            return;
        }
        match gathered {
            Ok(Gathered {
                ask,
                attached,
                mentions,
            }) => {
                let mentions = self.named_paths(mentions);
                if mentions.is_empty() && self.is_running() {
                    self.sending.set(false);
                    self.asked(setup, ask, attached);
                    return;
                }
                self.collect(ask, attached, mentions);
            }
            Err(reason) => {
                self.sending.set(false);
                self.report_error(Arc::from(reason), None);
            }
        }
    }

    fn abandoned_sending(&mut self, thread: &str) -> bool {
        if *self.open == thread {
            return false;
        }
        self.sending.set(false);
        if thread.is_empty() || self.threads.is_listed(thread) {
            let thread = Some(thread).filter(|thread| !thread.is_empty());
            self.report_error(tr!("ade.chat.unsent").into(), thread.map(str::to_owned));
        }
        true
    }

    fn collect(&mut self, ask: Ask, attached: Attached, mentions: Vec<String>) {
        self.sending.set(true);
        let running = self.is_running();
        let root = self.selected_root();
        let realm = self.realm;
        let thread = self.open.to_string();
        spawn_blocking(
            move || Collected {
                thread,
                catalogs: (!running).then(|| Catalogs::find(realm, &root)),
                mentioned: match mentions.is_empty() {
                    true => attached,
                    false => attached.join(attaching::mentioned(&root, &mentions)),
                },
                ask,
                root,
            },
            given_with_setup(|project, setup, collected: Collected| {
                project.collected(collected, setup);
            }),
        );
    }

    fn collected(&mut self, collected: Collected, setup: &mut Setup) {
        let Collected {
            thread,
            root,
            ask,
            catalogs,
            mentioned,
        } = collected;
        if let Some(catalogs) = catalogs {
            self.catalogued(&root, catalogs, setup);
        }
        if self.abandoned_sending(&thread) {
            return;
        }
        self.sending.set(false);
        self.asked(setup, ask, mentioned);
    }

    fn asked(&mut self, setup: &mut Setup, ask: Ask, mentioned: Attached) {
        self.ask(setup, ask, mentioned.attachments);
        if let Some(reason) = mentioned.refused
            && self.error_message.is_none()
        {
            self.report_error(Arc::from(reason), None);
        }
    }

    fn ask(&mut self, setup: &mut Setup, ask: Ask, mentioned: Vec<Attachment>) {
        if ask.sent_text().trim().is_empty() && self.attached.is_empty() && mentioned.is_empty() {
            return;
        }
        let mut attached = (*self.attached).clone();
        attached.extend(mentioned);
        let said = ask.text().to_owned();
        let ask = ask.with_attachments(attached);

        let sent = match self.is_running() {
            true => self.interject(ask),
            false => self.converse(ask, setup),
        };
        match sent {
            Ok(()) => {
                self.error_message.set(None);
                self.clear_said(&said);
                self.attached.clear();
            }
            Err(start_failed) => self.start_failed(start_failed),
        }
    }

    fn clear_said(&mut self, said: &str) {
        let draft = self.draft.text();
        match draft.trim_start().strip_prefix(said).map(str::trim) {
            Some("") => self.draft.reset(""),
            Some(since) => self.draft.set_text(since),
            None => {}
        }
    }

    fn compact(&mut self, setup: &mut Setup, focus: &str) {
        if !self.summary().is_some_and(|summary| summary.turns() > 0) {
            self.report_error(tr!("ade.chat.unfoldable").into(), None);
            return;
        }
        match self.fold(focus, setup) {
            Ok(()) => {
                self.error_message.set(None);
                self.draft.reset("");
            }
            Err(start_failed) => self.start_failed(start_failed),
        }
    }

    pub(super) fn converse(&mut self, ask: Ask, setup: &Setup) -> Result<(), StartError> {
        let (id, hired) = self.prepare(setup)?;
        let pointed = self.pointed_apps(&ask);
        let Some(runner) = self.runners.get_mut(&id) else {
            return Err(StartError::Silent);
        };
        let ask = runner.connecting(&pointed, ask);
        runner
            .ask(hired, ask)
            .map_err(|error| StartError::Message(unready(&error)))?;
        self.list(&id);
        Ok(())
    }

    fn fold(&mut self, focus: &str, setup: &Setup) -> Result<(), StartError> {
        let (id, hired) = self.prepare(setup)?;
        let Some(runner) = self.runners.get_mut(&id) else {
            return Err(StartError::Silent);
        };
        runner
            .compact(hired, focus)
            .map_err(|error| StartError::Message(unready(&error)))
    }

    fn prepare(&mut self, setup: &Setup) -> Result<(String, ConnectedModel), StartError> {
        let open = self.open.to_string();
        let mut fresh = (!self.holds(&open)).then(|| self.fresh());
        let hired = match fresh.as_mut() {
            Some(thread) => thread.connect_model(&setup.llm),
            None => match self.thread_mut_of(&open) {
                Some(thread) => thread.connect_model(&setup.llm),
                None => return Err(StartError::Silent),
            },
        }
        .map_err(|error| StartError::Message(labels::account_error(&error)))?;

        let root = match &fresh {
            Some(thread) => thread.worktree().unwrap_or(&self.root).to_owned(),
            None => self.selected_root(),
        };
        self.make_ready(&root)?;
        if !self.enter(root.clone(), setup) {
            self.refresh(&root, setup);
        }
        let ready = self
            .workspaces
            .get(&root)
            .is_some_and(|workspace| workspace.assistant().is_some());
        if !ready {
            if fresh.is_some() {
                self.abandon(&root);
            }
            return Err(StartError::Silent);
        }
        if let Some(thread) = fresh {
            self.begin_with(thread);
        }

        let id = self.open.to_string();
        self.attach_runner(&id, &root)?;
        Ok((id, hired))
    }

    fn make_ready(&self, root: &Path) -> Result<(), StartError> {
        let message = match self.realm {
            Realm::Chat => match std::fs::create_dir_all(root) {
                Ok(()) => return Ok(()),
                Err(error) => tr!("ade.chat.unready", reason = &error.to_string()),
            },
            Realm::Project if root.is_dir() => return Ok(()),
            Realm::Project => tr!(
                "ade.chat.worktree.gone",
                worktree = &labels::file_name(root)
            ),
        };
        Err(StartError::Message(message.into()))
    }

    pub(super) fn start_failed(&mut self, error: StartError) {
        if let StartError::Message(message) = error {
            self.report_error(message, None);
        }
    }
    pub(super) fn attach_runner(&mut self, thread: &str, root: &Path) -> Result<(), StartError> {
        let built = self.workspaces.get(root).map_or(0, Workspace::built);
        let has_runner = self.runners.get(thread).is_some_and(|runner| {
            runner.root() == root && (runner.built() == built || runner.is_occupied())
        });
        if has_runner {
            return Ok(());
        }

        let connection = self.runners.get(thread).map_or_else(
            || self.apps.connection(),
            |runner| runner.connection().clone(),
        );
        let previous = self.runners.get(thread).and_then(Runner::assistant);
        let Some(made) = self
            .workspaces
            .get(root)
            .and_then(Workspace::assistant)
            .map(|assistant| match previous {
                Some(previous) => assistant.refit(connection.shelf().clone(), previous),
                None => assistant.fresh(connection.shelf().clone()),
            })
        else {
            return Err(StartError::Silent);
        };
        let fitted = Fitted {
            root: root.to_owned(),
            built,
            assistant: made.map_err(|error| StartError::Message(unready(&error)))?,
        };
        if let Some(runner) = self.runners.get_mut(thread) {
            if let Some(ended) = runner.equip(fitted) {
                dispose(ended);
            }
            return Ok(());
        }
        let Some(held) = self.threads.take(thread) else {
            return Err(StartError::Silent);
        };
        let store = self.store_of(thread).cloned();
        let runner = Runner::open(held, fitted, connection, store, &self.handle);
        self.runners.insert(thread.to_owned(), runner);
        Ok(())
    }

    pub(super) fn select(&mut self, selection: Selection) {
        if self.is_blank_chat() {
            return;
        }
        let thread = self.open_or_begin();
        let Some(thread_state) = self.thread_mut_of(&thread) else {
            return;
        };
        if thread_state.selection() != Some(&selection) {
            thread_state.select(selection);
            self.keep(&thread);
        }
    }

    fn open_or_begin(&mut self) -> String {
        if self.holds(&self.open) {
            return self.open.to_string();
        }
        let thread = self.fresh();
        self.begin_with(thread)
    }

    fn fresh(&self) -> Thread {
        let mut thread = Thread::new();
        let folder = match self.realm {
            Realm::Chat => chat_folder(thread.id(), *self.lifetime),
            Realm::Project => Some(self.selected_root()).filter(|root| *root != self.root),
        };
        thread.set_worktree(folder);
        thread
    }

    fn begin_with(&mut self, thread: Thread) -> String {
        let id = thread.id().to_owned();
        self.terminals.rekey(&self.open, &id);
        self.open.set(id.clone());
        self.begun(&id);
        self.threads.begin(thread);
        id
    }

    pub(crate) fn replied(&mut self, thread: &str, reply: Reply) {
        if let Reply::CompactFailed(reason) = &reply {
            tracing::warn!(%reason, "failed to compact conversation");
        }
        let shown = *self.open == thread && self.runner().and_then(Runner::hand).is_none();
        let working = self.is_working(thread);
        let Some(runner) = self.runners.get_mut(thread) else {
            skip_view();
            return;
        };
        match runner.apply(&reply) {
            RunOutcome::AnswerUpdated if matches!(reply, Reply::Delta(_)) => {
                if !shown {
                    return skip_view();
                }
                let arriving = self.runners.get(thread).and_then(Runner::arriving);
                match self.transcript.stream(arriving) {
                    true => skip_view(),
                    false => self.settle(),
                }
            }
            RunOutcome::AnswerUpdated => self.settle(),
            RunOutcome::ThreadUpdated => {
                self.list(thread);
                self.settle();
            }
            RunOutcome::Finished => {
                let carried_on = matches!(reply, Reply::Done);
                let failed = matches!(reply, Reply::Failed(_));
                let resuming = self.stopped_by_sleep(thread, failed);
                if let Reply::Failed(trouble) = reply
                    && !resuming
                {
                    self.report_trouble(trouble, Some(thread.to_owned()));
                }
                self.list(thread);
                self.unheard(thread, carried_on);
                self.wake(thread);
                self.concluded(thread, working);
                if carried_on {
                    self.request_title(thread);
                }
                self.release_idle();
                self.sync_agent_folder();
                self.settle();
            }
        }
    }

    fn sync_agent_folder(&self) {
        if self.realm == Realm::Chat {
            return;
        }
        let root = self.root.clone();
        spawn_blocking(move || agent_folder::sync(&root), |(): ()| skip_view());
    }

    fn wake(&mut self, thread: &str) {
        if self.runners.get(thread).is_some_and(Runner::is_woken) {
            let thread = thread.to_owned();
            self.handle
                .say_with_setup(move |project, setup| project.woke(&thread, setup));
        }
    }

    pub(crate) fn woke(&mut self, thread: &str, setup: &Setup) {
        let Some(runner) = self.runners.get(thread) else {
            skip_view();
            return;
        };
        if !runner.is_woken() {
            return;
        }
        if let Err(message) = self.start_in(thread, setup, Runner::wake) {
            self.report_error(message, Some(thread.to_owned()));
        }
    }

    pub(super) fn start_in(
        &mut self,
        thread: &str,
        setup: &Setup,
        begin: impl FnOnce(&mut Runner, ConnectedModel) -> ade_thread::Result<bool>,
    ) -> Result<bool, Arc<str>> {
        let Some(runner) = self.runners.get_mut(thread) else {
            return Ok(false);
        };
        let hired = runner
            .connect(&setup.llm)
            .map_err(|error| labels::account_error(&error))?;
        if !begin(runner, hired).map_err(|error| unready(&error))? {
            return Ok(false);
        }
        self.unmark(thread);
        self.list(thread);
        Ok(true)
    }

    pub(crate) fn delete_all(&mut self, threads: &[String]) {
        let (open, rest): (Vec<_>, Vec<_>) =
            threads.iter().partition(|thread| **thread == *self.open);
        let mut left = Vec::new();
        for thread in rest.into_iter().chain(open) {
            let desk = self.runners.remove(thread).map(|mut runner| {
                runner.halt();
                runner.into_desk()
            });
            let folder = self.release_folder(thread);
            self.forget(thread);
            if desk.is_some() || folder.is_some() {
                left.push((desk, folder));
            }
        }
        if left.is_empty() {
            return;
        }
        spawn_blocking(
            move || {
                for (desk, folder) in left {
                    drop(desk);
                    if let Some(folder) = folder {
                        remove_folder(&folder);
                    }
                }
            },
            |(): ()| skip_view(),
        );
    }

    fn forget(&mut self, thread: &str) {
        match self.store.as_ref() {
            Some(store) => store.discard(thread),
            None => {
                self.doomed.insert(thread.to_owned());
            }
        }
        self.threads.forget(thread);
        self.drafts.forget(thread);
        self.terminals.close(thread);
        if *self.open == thread {
            let next = match self.realm {
                Realm::Chat => String::new(),
                Realm::Project => self.threads.first(),
            };
            self.open.set(next);
            self.uncover();
            self.screens.leave_thread();
            self.restore_draft();
            self.transcript.forget();
            self.read_history();
        }
    }

    pub(super) fn keep(&mut self, id: &str) {
        match self.runners.get(id) {
            Some(runner) => {
                runner.keep();
                self.list(id);
            }
            None => {
                let store = self.store_of(id).cloned();
                self.threads.keep(id, store.as_ref());
            }
        }
    }

    pub(super) fn list(&mut self, id: &str) {
        if let Some(runner) = self.runners.get(id) {
            let summary = runner.thread().summary();
            self.threads.list(summary);
        }
    }

    pub(super) fn holds(&self, id: &str) -> bool {
        self.runners.get(id).is_some() || self.threads.holds(id)
    }

    pub(super) fn thread_of(&self, id: &str) -> Option<&Thread> {
        match self.runners.get(id) {
            Some(runner) => Some(runner.thread()),
            None => self.threads.get(id),
        }
    }

    pub(super) fn thread_mut_of(&mut self, id: &str) -> Option<&mut Thread> {
        let Project {
            runners, threads, ..
        } = self;
        match runners.get_mut(id) {
            Some(runner) => Some(runner.thread_mut()),
            None => threads.get_mut(id),
        }
    }
}
