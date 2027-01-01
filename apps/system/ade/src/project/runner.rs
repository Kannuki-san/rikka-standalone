use rikka_sync::Mutex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use ade_chat::{AskForm, QuestionQueue};
use ade_stage::Stage;
use ade_thread::{
    Answer, Ask, Assistant, Desk, DeskEvent, Job, Notice, QueuedAsk, Replies, Reply, RunOutcome,
    Store, Subagent, Thread,
};
use ade_turns::Kept;
use rikka_agent::ToolKit;
use rikka_app::prelude::*;
use rikka_assist::{App, Connection};
use rikka_llm_accounts::{ConnectedModel, Llm};

use crate::project::act::dispose;
use crate::project::exhibition::{Exhibition, ExhibitionId};
use crate::project::handle::ProjectHandle;
use crate::project::state::Project;

pub(crate) struct Runner {
    root: PathBuf,
    built: u64,
    hired: Option<ConnectedModel>,
    desk: Desk,
    connection: Connection,
    main: Exhibition,
    agents: Tracked<BTreeMap<u64, Exhibition>>,
    asks: Tracked<QuestionQueue>,
    running: Tracked<bool>,
    busy: Tracked<bool>,
    waiting: Tracked<Vec<QueuedAsk>>,
    jobs: Tracked<Vec<Job>>,
    asked: Vec<u64>,
    kept_to_answer: Vec<Kept>,
    watching: Arc<Mutex<Option<u64>>>,
    shown: Tracked<Option<u64>>,
    shown_filled: Tracked<u64>,
    handle: ProjectHandle,
}

pub(crate) struct Fitted {
    pub(crate) root: PathBuf,
    pub(crate) built: u64,
    pub(crate) assistant: Assistant,
}

impl Runner {
    pub(crate) fn open(
        thread: Thread,
        fitted: Fitted,
        connection: Connection,
        store: Option<Store>,
        handle: &ProjectHandle,
    ) -> Runner {
        let id = thread.id().to_owned();
        let mut desk = Desk::new(thread);
        if let Some(store) = store {
            desk.keep_in(store);
        }
        let notify = handle.clone();
        desk.watch(move |event| {
            let id = id.clone();
            notify.say(move |project| project.desk_event(&id, event));
        });
        let main = Exhibition::new(desk.thread().id());
        let mut runner = Runner {
            root: PathBuf::new(),
            built: 0,
            hired: None,
            desk,
            connection,
            main,
            agents: Tracked::default(),
            asks: Tracked::default(),
            running: Tracked::new(false),
            busy: Tracked::new(false),
            waiting: Tracked::default(),
            jobs: Tracked::default(),
            asked: Vec::new(),
            kept_to_answer: Vec::new(),
            watching: Arc::default(),
            shown: Tracked::new(None),
            shown_filled: Tracked::new(0),
            handle: handle.clone(),
        };
        let _unequipped = runner.equip(fitted);
        runner
    }

    pub(crate) fn equip(&mut self, fitted: Fitted) -> Option<Assistant> {
        let Fitted {
            root,
            built,
            assistant,
        } = fitted;
        self.root = root;
        self.built = built;
        let previous = self.desk.equip(assistant);
        self.mirror_desk();
        self.watch();
        self.exhibit_agents();
        previous
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn built(&self) -> u64 {
        self.built
    }

    pub(crate) fn thread(&self) -> &Thread {
        self.desk.thread()
    }

    pub(crate) fn thread_mut(&mut self) -> &mut Thread {
        self.desk.thread_mut()
    }

    pub(crate) fn keep(&self) {
        self.desk.keep();
    }

    pub(crate) fn keep_in(&mut self, store: Store) {
        self.desk.keep_in(store);
    }

    pub(crate) fn exhibition(&self) -> Option<&Exhibition> {
        match self.watching() {
            Some(job) => self.agents.get(&job),
            None => Some(&self.main),
        }
    }

    pub(crate) fn exhibition_mut(&mut self) -> Option<&mut Exhibition> {
        match self.watching() {
            Some(job) => self.agents.nested_mut().get_mut(&job),
            None => Some(&mut self.main),
        }
    }

    pub(crate) fn exhibition_of(&mut self, id: ExhibitionId) -> Option<&mut Exhibition> {
        std::iter::once(&mut self.main)
            .chain(self.agents.nested_mut().values_mut())
            .find(|exhibition| exhibition.id() == id)
    }

    pub(crate) fn assistant(&self) -> Option<&Assistant> {
        self.desk.assistant()
    }

    pub(crate) fn is_running(&self) -> bool {
        *self.running
    }

    pub(crate) fn arriving(&self) -> Option<&Answer> {
        self.desk.answer()
    }

    pub(crate) fn watching(&self) -> Option<u64> {
        *self.shown
    }

    pub(crate) fn watch_agent(&mut self, job: u64) {
        self.show(Some(job));
    }

    pub(crate) fn watch_main(&mut self) {
        self.show(None);
    }

    fn show(&mut self, job: Option<u64>) {
        *self.watching.lock() = job;
        self.shown.set(job);
        self.exhibit_agents();
    }

    fn exhibit_agents(&mut self) {
        let crew = self.desk.assistant().and_then(Assistant::subagents);
        let machine = |job: u64| crew.and_then(|crew| crew.machine(job));
        let ended: Vec<u64> = self
            .agents
            .iter()
            .filter(|(job, exhibition)| {
                !machine(**job).is_some_and(|machine| exhibition.shows(&machine))
            })
            .map(|(job, _)| *job)
            .collect();
        for job in ended {
            self.agents.remove(&job);
        }

        let Some(job) = self.watching().filter(|job| !self.agents.contains_key(job)) else {
            return;
        };
        if let Some(machine) = machine(job).as_ref().and_then(Weak::upgrade) {
            let mut exhibition = Exhibition::new(self.desk.thread().id());
            exhibition.follow(&machine, &self.handle);
            dispose(machine);
            self.agents.insert(job, exhibition);
        }
    }

    pub(crate) fn is_shown_running(&self) -> bool {
        match self.watching() {
            Some(job) => self
                .jobs
                .iter()
                .any(|shown| shown.id() == job && shown.state().is_running()),
            None => self.is_running(),
        }
    }

    pub(crate) fn shown_filled(&self) -> u64 {
        *self.shown_filled
    }

    pub(crate) fn mirror(&mut self, hand: Option<&Subagent>) {
        self.shown_filled
            .set(hand.map_or(0, |hand| hand.thread().context_tokens()));
    }

    #[must_use]
    pub(crate) fn hand(&self) -> Option<Subagent> {
        let job = self.watching()?;
        self.desk.assistant()?.subagents()?.get(job)
    }

    pub(crate) fn asking(&self) -> Option<&AskForm> {
        self.asks.open()
    }

    pub(crate) fn heard(&mut self, event: DeskEvent) {
        self.desk.heard(event);
        self.mirror_desk();
        self.exhibit_agents();
    }

    pub(crate) fn connect(&mut self, llm: &Llm) -> rikka_llm_accounts::Result<ConnectedModel> {
        self.desk.connect(llm)
    }

    pub(crate) fn hired(&self) -> Option<&ConnectedModel> {
        self.hired.as_ref()
    }

    pub(crate) fn ask(&mut self, hired: ConnectedModel, ask: Ask) -> ade_thread::Result<()> {
        self.hired = Some(hired.clone());
        let replies = self
            .desk
            .ask(hired, ask)
            .inspect_err(|_| self.reconnect())?;
        self.say(replies);
        Ok(())
    }

    pub(crate) fn connection(&self) -> &Connection {
        &self.connection
    }

    fn connected_apps(&self) -> Vec<String> {
        let mut kits: Vec<String> = self
            .desk
            .thread()
            .connected()
            .iter()
            .map(|kit| kit.to_string())
            .collect();
        for kit in self
            .desk
            .queued()
            .iter()
            .flat_map(|queued| queued.ask().connected())
        {
            if !kits.iter().any(|known| known.eq_ignore_ascii_case(kit)) {
                kits.push(kit.clone());
            }
        }
        kits
    }

    pub(crate) fn connecting(&self, pointed: &[App], ask: Ask) -> Ask {
        let mut connected = self.connected_apps();
        let fresh: Vec<String> = pointed
            .iter()
            .map(|app| app.kit().to_owned())
            .filter(|kit| {
                !connected
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(kit))
            })
            .collect();
        if fresh.is_empty() {
            return ask;
        }
        connected.extend(fresh.iter().cloned());
        self.connection.set_kits(connected);
        let kits: Vec<ToolKit> = fresh
            .iter()
            .filter_map(|kit| self.connection.kit(kit))
            .collect();
        let notes = kits
            .iter()
            .filter_map(|kit| self.desk.assistant()?.connected_note(kit))
            .collect();
        let names = kits.iter().map(|kit| kit.name().to_owned()).collect();
        ask.connecting(names).with_context(notes)
    }

    pub(crate) fn reconnect(&self) {
        self.connection.set_kits(self.connected_apps());
    }

    pub(crate) fn wake(&mut self, hired: ConnectedModel) -> ade_thread::Result<bool> {
        let Some(replies) = self.desk.wake(hired)? else {
            return Ok(false);
        };
        self.say(replies);
        Ok(true)
    }

    pub(crate) fn compact(&mut self, hired: ConnectedModel, focus: &str) -> ade_thread::Result<()> {
        let replies = self.desk.compact(hired, focus)?;
        self.say(replies);
        Ok(())
    }

    fn say(&mut self, replies: Replies) {
        self.running.set(true);
        self.mirror_desk();
        let thread = self.desk.thread().id().to_owned();
        stream(replies, move |project: &mut Project, reply: Reply| {
            project.replied(&thread, reply)
        });
    }

    pub(crate) fn apply(&mut self, reply: &Reply) -> RunOutcome {
        let applied = self.desk.apply(reply);
        match applied {
            RunOutcome::Finished => {
                self.running.set(false);
                self.mirror_desk();
            }
            RunOutcome::ThreadUpdated if matches!(reply, Reply::Interjected { .. }) => {
                self.mirror_desk();
            }
            RunOutcome::ThreadUpdated | RunOutcome::AnswerUpdated => {}
        }
        applied
    }

    pub(crate) fn waiting(&self) -> &[QueuedAsk] {
        &self.waiting
    }

    pub(crate) fn interject(&mut self, ask: Ask) -> Result<u64, Box<Ask>> {
        let id = self.desk.interject(ask);
        self.mirror_desk();
        id
    }

    pub(crate) fn unqueue(&mut self, id: u64) -> Option<Ask> {
        let ask = self.desk.withdraw(id);
        self.mirror_desk();
        ask
    }

    pub(crate) fn unheard(&mut self) -> Vec<Ask> {
        let unheard = self.desk.recall();
        self.mirror_desk();
        unheard
    }

    pub(crate) fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub(crate) fn stop_job(&self, id: u64) {
        self.desk.interrupt_job(id);
    }

    pub(crate) fn is_woken(&self) -> bool {
        self.desk.is_woken()
    }

    pub(crate) fn is_busy(&self) -> bool {
        *self.busy
    }

    pub(crate) fn runs_commands(&self) -> bool {
        self.runs(ade_thread::Kind::Command)
    }

    fn runs(&self, kind: ade_thread::Kind) -> bool {
        self.jobs
            .iter()
            .any(|job| job.kind() == kind && job.state().is_running())
    }

    pub(crate) fn is_occupied(&self) -> bool {
        self.desk.is_occupied()
    }

    pub(crate) fn post(&mut self, notice: Notice) {
        if let Some(assistant) = self.desk.assistant() {
            assistant.notices().post(notice);
        }
        self.mirror_desk();
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.desk.is_idle() && !self.main.is_busy()
    }

    pub(crate) fn stop(&mut self) -> Vec<Ask> {
        let unheard = self.desk.stop();
        self.mirror_desk();
        unheard
    }

    pub(crate) fn halt(&mut self) {
        let _unheard = self.desk.halt();
        self.mirror_desk();
    }

    pub(crate) fn into_desk(self) -> Desk {
        self.desk
    }

    pub(crate) fn choose(&mut self, option: usize) {
        if let Some(AskForm::Questions(asking)) = self.asks.open_mut() {
            asking.choose(option);
        }
    }

    pub(crate) fn wrote(&mut self) {
        if let Some(AskForm::Questions(asking)) = self.asks.open_mut() {
            asking.wrote();
        }
    }

    pub(crate) fn back(&mut self) {
        if let Some(AskForm::Questions(asking)) = self.asks.open_mut() {
            asking.back();
        }
    }

    pub(crate) fn ahead(&mut self) {
        if let Some((id, picked)) = self.asks.ahead() {
            self.desk.respond(id, picked);
        }
    }

    pub(crate) fn reveal(&mut self, at: usize) {
        match self.asks.open_mut() {
            Some(AskForm::Secrets(asking)) => asking.reveal(at),
            Some(AskForm::Password(asking)) => asking.reveal(),
            _ => {}
        }
    }

    pub(crate) fn typed(&mut self) {
        let _changed: &mut QuestionQueue = &mut self.asks;
    }

    pub(crate) fn remember_password(&mut self, remember: bool) {
        if let Some(AskForm::Password(asking)) = self.asks.open_mut() {
            asking.remember(remember);
        }
    }

    pub(crate) fn give(&mut self) {
        if let Some((id, given)) = self.asks.give() {
            self.desk.respond(id, given);
        }
    }

    pub(crate) fn decline(&mut self) {
        if let Some((id, declined)) = self.asks.decline() {
            self.desk.respond(id, declined);
        }
    }

    fn mirror_desk(&mut self) {
        self.running.set(self.desk.is_answering());
        self.waiting.set(self.desk.queued().to_vec());
        self.reconnect();
        let jobs = self.desk.jobs();
        let moved = jobs.len() != self.jobs.len()
            || std::iter::zip(jobs, self.jobs.iter()).any(|(job, shown)| {
                job.id() != shown.id()
                    || job.state() != shown.state()
                    || job.label() != shown.label()
            });
        if moved {
            *self.jobs = jobs.to_vec();
        }
        let waking = self
            .desk
            .assistant()
            .is_some_and(|assistant| assistant.notices().is_waking());
        self.busy
            .set(*self.running || waking || self.runs(ade_thread::Kind::Agent));
        let asked: Vec<u64> = self
            .desk
            .questions()
            .iter()
            .map(|survey| survey.id())
            .collect();
        if asked != self.asked {
            self.asks.track(self.desk.questions());
            self.kept_to_answer = match asked.is_empty() {
                true => Vec::new(),
                false => self.keep_open(),
            };
            self.asked = asked;
        }
    }

    fn keep_open(&self) -> Vec<Kept> {
        let mut kept = self.main.with_stage(Stage::keep_open).unwrap_or_default();
        let Some(crew) = self.desk.assistant().and_then(Assistant::subagents) else {
            return kept;
        };
        let agents = self.jobs.iter().filter_map(|job| crew.machine(job.id()));
        for machine in agents.filter_map(|machine| machine.upgrade()) {
            kept.extend(
                Stage::of(&*machine)
                    .map(Stage::keep_open)
                    .unwrap_or_default(),
            );
            dispose(machine);
        }
        kept
    }

    fn watch(&mut self) {
        let Some(assistant) = self.desk.assistant() else {
            return;
        };
        let thread = self.desk.thread().id().to_owned();
        if let Some(crew) = assistant.subagents() {
            let notify = self.handle.clone();
            let thread = thread.clone();
            let watching = Arc::clone(&self.watching);
            crew.watch(move |job| {
                if *watching.lock() != Some(job) {
                    return;
                }
                let thread = thread.clone();
                notify.reach(move |project| project.agent_said(&thread));
            });
        }

        let Some(machine) = assistant.machine() else {
            return;
        };
        self.main.follow(machine, &self.handle);
        if let Some(stage) = Stage::of(&**machine) {
            let notify = self.handle.clone();
            stage.apps().watch_pointing(move |place| {
                let thread = thread.clone();
                notify.say(move |project| project.pointed_at(&thread, &place));
            });
        }
    }
}

impl std::fmt::Debug for Runner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runner")
            .field("root", &self.root)
            .field("running", &self.is_running())
            .finish_non_exhaustive()
    }
}
