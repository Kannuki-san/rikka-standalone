use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Weak};
use std::time::Duration;

use ade_turns::{Kept, Turns};
use rikka_assist::{AppLink, HostLine, Opening};
use rikka_embed::Embed;
use rikka_file_edit::History;
use rikka_sync::Mutex;
use rikka_tool::ToolKitSet;
use tokio::task::AbortHandle;

use crate::error::{Error, Result};
use crate::installed::{AgentApp, Installed};
use crate::process::Process;
use crate::recorded::recorded;
use crate::stage::Embedding;
use crate::usage::Usage;

const LAUNCH_PATIENCE: Duration = Duration::from_secs(60);

const ACTIVATION_TOKEN: &str = "XDG_ACTIVATION_TOKEN";

const EXIT_THREAD: &str = "ade-app-exit";

const ENDED: &str = "this conversation has ended";

type Watcher = Arc<dyn Fn() + Send + Sync>;

type Pointer = Arc<dyn Fn(String) + Send + Sync>;

type SharedHistory = Arc<Mutex<Option<History>>>;

/// An app the agent has open, with the screen its windows are on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedApp {
    pub id: u64,
    pub kit: String,
    pub title: String,
    pub embed: Embed,
    /// Who is using it. It closes once nobody does for long enough.
    pub turns: Turns,
    /// Its files open in another app, since people do not open this one themselves.
    pub opens_elsewhere: bool,
}

/// The apps one agent opens for itself.
///
/// Their tools are on the shelf from the start; an app starts with the first call that needs
/// it and stays until it is closed, nobody used it for long enough or the last clone goes.
/// Unsaved changes keep it open.
#[derive(Clone)]
pub struct HostedApps(Arc<Inner>);

#[derive(Clone)]
pub(crate) struct Hosting {
    pub(crate) installed: Installed,
    pub(crate) embedding: Embedding,
    pub(crate) patience: Duration,
    pub(crate) root: PathBuf,
    pub(crate) is_confined: bool,
}

pub(crate) struct Inner {
    hosting: Hosting,
    shelf: ToolKitSet,
    usages: Mutex<HashMap<String, Arc<Usage>>>,
    open: Mutex<Open>,
    watcher: Mutex<Option<Watcher>>,
    pointer: Mutex<Option<Pointer>>,
    history: SharedHistory,
}

#[derive(Default)]
struct Open {
    last: u64,
    apps: Vec<Running>,
}

struct Running {
    _process: Process,
    shown: OpenedApp,
    link: Option<AppLink>,
    app: AgentApp,
    resting: Option<Resting>,
}

struct Resting(AbortHandle);

impl Drop for Resting {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What came of opening an app's work outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handover {
    Opened,
    /// The app has no file open that another app could show.
    Empty,
    /// The app holds changes that no file has yet, so nothing was opened.
    Unsaved,
}

pub(crate) struct Follower(Weak<Inner>);

impl Follower {
    pub(crate) fn is_alive(&self) -> bool {
        self.0.strong_count() > 0
    }

    pub(crate) fn restock(&self, apps: &[AgentApp]) {
        if let Some(inner) = self.0.upgrade() {
            Inner::restock(&inner, apps);
        }
    }
}

impl HostedApps {
    pub(crate) fn new(hosting: Hosting) -> HostedApps {
        HostedApps::with(hosting, SharedHistory::default())
    }

    fn with(hosting: Hosting, history: SharedHistory) -> HostedApps {
        let installed = hosting.installed.clone();
        let inner = Arc::new(Inner {
            hosting,
            shelf: ToolKitSet::new(),
            usages: Mutex::default(),
            open: Mutex::default(),
            watcher: Mutex::default(),
            pointer: Mutex::default(),
            history,
        });
        installed.followed_by(Follower(Arc::downgrade(&inner)));
        HostedApps(inner)
    }

    pub(crate) fn isolated(&self) -> HostedApps {
        HostedApps::new(self.0.hosting.clone())
    }

    /// Apps of their own for an agent of the same conversation, whose history they keep files in.
    pub(crate) fn for_subagent(&self) -> HostedApps {
        HostedApps::with(self.0.hosting.clone(), Arc::clone(&self.0.history))
    }

    pub(crate) fn shelf(&self) -> &ToolKitSet {
        &self.0.shelf
    }

    #[must_use]
    pub fn opened(&self) -> Vec<OpenedApp> {
        let open = self.0.open.lock();
        open.apps
            .iter()
            .map(|running| running.shown.clone())
            .collect()
    }

    /// Keeps the files apps change in `history` as they were.
    pub(crate) fn keep_files_in(&self, history: History) {
        *self.0.history.lock() = Some(history);
    }

    /// Calls `watcher`, from any thread, whenever [`HostedApps::opened`] changed.
    pub fn watch(&self, watcher: impl Fn() + Send + Sync + 'static) {
        *self.0.watcher.lock() = Some(Arc::new(watcher));
    }

    /// Calls `pointer`, from any thread, with every place the person points at in an app.
    pub fn watch_pointing(&self, pointer: impl Fn(String) + Send + Sync + 'static) {
        *self.0.pointer.lock() = Some(Arc::new(pointer));
    }

    /// Opens the files an app has open in the person's own copy of it, which `token` lets raise
    /// its window. The files of an app only agents use open in whatever the person opens them with.
    pub async fn open_outside(
        &self,
        id: u64,
        token: Option<String>,
    ) -> std::result::Result<Handover, String> {
        let reached = {
            let open = self.0.open.lock();
            open.apps
                .iter()
                .find(|running| running.shown.id == id)
                .and_then(|running| {
                    let link = running.link.clone()?;
                    Some((link, running.app.clone()))
                })
        };
        let (link, app) = reached.ok_or_else(|| "the app is not open".to_owned())?;
        let documents = link.documents(app.manifest().kit()).await?;
        if documents.unsaved {
            return Ok(Handover::Unsaved);
        }
        let openers = openers(&app, documents.files);
        if openers.is_empty() {
            return Ok(Handover::Empty);
        }
        for mut command in openers {
            if let Some(token) = &token {
                command.env(ACTIVATION_TOKEN, token);
            }
            rikka_open::spawn_detached(&mut command).map_err(|error| error.to_string())?;
        }
        Ok(Handover::Opened)
    }

    pub(crate) async fn put_away(&self, kit: &str, discard: bool) -> Result<bool, String> {
        let found = {
            let open = self.0.open.lock();
            open.apps
                .iter()
                .find(|running| running.shown.kit.eq_ignore_ascii_case(kit))
                .map(|running| {
                    let shown = &running.shown;
                    (shown.id, shown.kit.clone(), running.link.clone())
                })
        };
        let Some((id, kit, link)) = found else {
            return Ok(false);
        };
        if !discard && let Some(link) = link.filter(|link| !link.is_closed()) {
            saved(&link, &kit, &self.0.usage(&kit).turns).await?;
        }
        let inner = Arc::clone(&self.0);
        tokio::task::spawn_blocking(move || inner.ended(id))
            .await
            .map_err(|error| error.to_string())?;
        Ok(true)
    }

    pub(crate) fn keep_open(&self) -> Vec<Kept> {
        let usages = self.0.usages.lock();
        usages.values().map(|usage| usage.turns.keep()).collect()
    }

    /// Closes an app's windows as the person would, so that it can still ask to save; an app
    /// without a window ends at once.
    pub fn close(&self, id: u64) {
        let Some(app) = self.opened().into_iter().find(|app| app.id == id) else {
            return;
        };
        let windows = app.embed.windows();
        if windows.is_empty() {
            self.0.ended(id);
        }
        for window in windows {
            app.embed.close_window(window.id);
        }
    }
}

impl std::fmt::Debug for HostedApps {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HostedApps")
            .field("opened", &self.opened())
            .finish_non_exhaustive()
    }
}

impl Inner {
    fn restock(inner: &Arc<Inner>, apps: &[AgentApp]) {
        let apps = apps
            .iter()
            .filter_map(|app| match inner.hosting.is_confined {
                true => app.confined(),
                false => Some(app.clone()),
            });
        inner.shelf.replace(apps.map(|app| {
            let opener = Arc::downgrade(inner);
            let opened = app.clone();
            let owner = opener.clone();
            let kit = app.manifest().toolkit(&Opening::new(move || {
                let opener = opener.clone();
                let app = opened.clone();
                async move {
                    tokio::spawn(reach(opener, app))
                        .await
                        .map_err(|error| error.to_string())?
                }
            }));
            recorded(&kit, &owner, &inner.usage(kit.name()))
        }));
    }

    fn usage(&self, kit: &str) -> Arc<Usage> {
        Arc::clone(self.usages.lock().entry(kit.to_owned()).or_default())
    }

    pub(crate) fn root(&self) -> &Path {
        &self.hosting.root
    }

    pub(crate) fn history(&self) -> Option<History> {
        self.history.lock().clone()
    }

    /// The files the app of `kit` has open, if it runs.
    pub(crate) async fn documents(&self, kit: &str) -> Vec<PathBuf> {
        let Some(link) = self.live(kit) else {
            return Vec::new();
        };
        let documents = link.documents(kit).await;
        documents.map_or_else(|_| Vec::new(), |documents| documents.files)
    }

    fn live(&self, kit: &str) -> Option<AppLink> {
        let open = self.open.lock();
        open.apps
            .iter()
            .find(|running| running.shown.kit == kit)?
            .link
            .clone()
            .filter(|link| !link.is_closed())
    }

    fn launch(self: &Arc<Inner>, app: &AgentApp) -> Result<(u64, HostLine)> {
        let embed = self.hosting.embedding.start()?;
        let observing = Arc::downgrade(self);
        embed.observe(move || {
            if let Some(inner) = observing.upgrade() {
                inner.changed();
            }
        });
        let failed = |source| Error::Launch {
            program: app.program().path().display().to_string(),
            source,
        };
        let (process, mut child, line) =
            Process::start(app.program(), &embed, &self.hosting.root).map_err(failed)?;
        let turns = self.usage(app.manifest().kit()).turns.clone();
        let (id, replaced) = {
            let mut open = self.open.lock();
            open.last += 1;
            let id = open.last;
            let replaced: Vec<Running> = open
                .apps
                .extract_if(.., |running| running.shown.kit == app.manifest().kit())
                .collect();
            open.apps.push(Running {
                shown: OpenedApp {
                    id,
                    kit: app.manifest().kit().to_owned(),
                    title: app.manifest().title().to_owned(),
                    embed,
                    turns,
                    opens_elsewhere: app.is_only_for_agents(),
                },
                link: None,
                _process: process,
                app: app.clone(),
                resting: None,
            });
            (id, replaced)
        };
        drop(replaced);
        let waiting = Arc::downgrade(self);
        std::thread::Builder::new()
            .name(EXIT_THREAD.to_owned())
            .spawn(move || {
                if let Err(error) = child.wait() {
                    tracing::warn!(%error, "lost track of an agent's app");
                }
                if let Some(inner) = waiting.upgrade() {
                    inner.ended(id);
                }
            })
            .map_err(failed)?;
        self.changed();
        Ok((id, line))
    }

    fn answered(self: &Arc<Inner>, id: u64, kit: &str, link: &AppLink) {
        if let Some(running) = self
            .open
            .lock()
            .apps
            .iter_mut()
            .find(|running| running.shown.id == id)
        {
            running.link = Some(link.clone());
            let resting = tokio::spawn(rest_unused(
                Arc::downgrade(self),
                id,
                link.clone(),
                kit.to_owned(),
            ));
            running.resting = Some(Resting(resting.abort_handle()));
        }
        tokio::spawn(follow_pointing(
            Arc::downgrade(self),
            link.clone(),
            kit.to_owned(),
        ));
    }

    fn rest(&self, id: u64, usage: &Usage, files: Vec<PathBuf>) -> bool {
        let gone = {
            let mut open = self.open.lock();
            let Some(at) = open.apps.iter().position(|running| running.shown.id == id) else {
                return true;
            };
            if !usage.turns.unused_in(self.hosting.patience).is_zero() {
                return false;
            }
            usage.rested(files);
            open.apps.remove(at)
        };
        tracing::info!(
            app = gone.shown.kit,
            "an app closes, since nobody used it for a while"
        );
        drop(gone);
        self.changed();
        true
    }

    fn ended(&self, id: u64) {
        let gone: Vec<Running> = {
            let mut open = self.open.lock();
            open.apps
                .extract_if(.., |running| running.shown.id == id)
                .collect()
        };
        if gone.is_empty() {
            return;
        }
        drop(gone);
        self.changed();
    }

    fn changed(&self) {
        let watcher = self.watcher.lock().clone();
        if let Some(watcher) = watcher {
            watcher();
        }
    }
}

/// The link to `app`, which starts first if it does not run. The apps are let go while one starts,
/// so that it ends with them.
async fn reach(owner: Weak<Inner>, app: AgentApp) -> Result<AppLink, String> {
    let held = || owner.upgrade().ok_or_else(|| ENDED.to_owned());
    let kit = app.manifest().kit().to_owned();
    let title = app.manifest().title().to_owned();
    let usage = held()?.usage(&kit);
    let _starting = usage.starting.lock().await;
    let inner = held()?;
    if let Some(link) = inner.live(&kit) {
        return Ok(link);
    }
    let (id, line) = tokio::task::spawn_blocking(move || inner.launch(&app))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    let answered = match tokio::time::timeout(LAUNCH_PATIENCE, line.answered()).await {
        Ok(Ok(link)) => Ok(link),
        Ok(Err(reason)) => Err(format!("{title} ended before it was ready: {reason}")),
        Err(_) => Err(format!(
            "{title} did not open within {} seconds",
            LAUNCH_PATIENCE.as_secs()
        )),
    };
    let inner = held()?;
    match &answered {
        Ok(link) => inner.answered(id, &kit, link),
        Err(_) => tokio::task::spawn_blocking(move || inner.ended(id))
            .await
            .map_err(|error| error.to_string())?,
    }
    answered
}

async fn saved(link: &AppLink, kit: &str, turns: &Turns) -> Result<(), String> {
    loop {
        let uses = turns.uses();
        let documents = link.documents(kit).await.map_err(|reason| {
            format!(
                "stays open, since it does not tell whether everything is saved ({reason}); \
                 `discard` closes it"
            )
        })?;
        if documents.unsaved {
            return Err(
                "stays open, since it has unsaved changes; save them, or `discard` them".to_owned(),
            );
        }
        if !uses.has_any() {
            return Ok(());
        }
    }
}

async fn rest_unused(owner: Weak<Inner>, id: u64, link: AppLink, kit: String) {
    let Some((usage, patience)) = owner
        .upgrade()
        .map(|inner| (inner.usage(&kit), inner.hosting.patience))
    else {
        return;
    };
    loop {
        usage.turns.unused_for(patience).await;
        let mut uses = usage.turns.uses();
        if !usage.turns.unused_in(patience).is_zero() {
            continue;
        }
        let files = match link.documents(&kit).await {
            Ok(documents) if !documents.unsaved => documents.files,
            unsaved => {
                if let Err(error) = unsaved {
                    tracing::warn!(
                        error,
                        kit,
                        "an unused app stays open, since it may hold changes"
                    );
                }
                uses.next().await;
                continue;
            }
        };
        let Some(inner) = owner.upgrade() else {
            return;
        };
        let usage = Arc::clone(&usage);
        let resting = tokio::task::spawn_blocking(move || inner.rest(id, &usage, files));
        if resting.await.unwrap_or(true) {
            return;
        }
    }
}

async fn follow_pointing(inner: Weak<Inner>, link: AppLink, kit: String) {
    while let Ok(place) = link.pointed(&kit).await {
        let Some(inner) = inner.upgrade() else {
            return;
        };
        let pointer = inner.pointer.lock().clone();
        if let Some(pointer) = pointer {
            pointer(place);
        }
    }
}

fn openers(app: &AgentApp, files: Vec<PathBuf>) -> Vec<Command> {
    if !app.is_only_for_agents() {
        let mut command = app.program().command();
        command.args(files);
        return vec![command];
    }
    let openers = files.iter().filter_map(|file| {
        let mut words = rikka_open::opener(&file.to_string_lossy()).into_iter();
        let mut command = Command::new(words.next()?);
        command.args(words);
        Some(command)
    });
    openers.collect()
}
