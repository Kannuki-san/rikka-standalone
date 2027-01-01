use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Weak};
use std::time::Duration;

use rikka_assist::{AppLink, HostLine, Opening};
use rikka_embed::Embed;
use rikka_file_edit::History;
use rikka_sync::Mutex;
use rikka_tool::ToolKitSet;

use crate::error::{Error, Result};
use crate::installed::{AgentApp, Installed};
use crate::process::Process;
use crate::recorded::recorded;
use crate::stage::Embedding;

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
    /// Its files open in another app, since people do not open this one themselves.
    pub opens_elsewhere: bool,
}

/// The apps one agent opens for itself.
///
/// Their tools are on the shelf from the start; an app starts with the first call that needs
/// it and stays until it is closed or the last clone goes.
#[derive(Clone)]
pub struct HostedApps(Arc<Inner>);

pub(crate) struct Inner {
    installed: Installed,
    embedding: Embedding,
    root: PathBuf,
    is_confined: bool,
    shelf: ToolKitSet,
    turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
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
    #[must_use]
    pub fn new(installed: Installed, embedding: Embedding, root: PathBuf) -> HostedApps {
        HostedApps::with(installed, embedding, root, false, SharedHistory::default())
    }

    /// Only the apps that can be kept to `root`, and those kept to it.
    #[must_use]
    pub fn confined(installed: Installed, embedding: Embedding, root: PathBuf) -> HostedApps {
        HostedApps::with(installed, embedding, root, true, SharedHistory::default())
    }

    fn with(
        installed: Installed,
        embedding: Embedding,
        root: PathBuf,
        is_confined: bool,
        history: SharedHistory,
    ) -> HostedApps {
        let inner = Arc::new(Inner {
            installed: installed.clone(),
            embedding,
            root,
            is_confined,
            shelf: ToolKitSet::new(),
            turns: Mutex::default(),
            open: Mutex::default(),
            watcher: Mutex::default(),
            pointer: Mutex::default(),
            history,
        });
        installed.followed_by(Follower(Arc::downgrade(&inner)));
        HostedApps(inner)
    }

    pub(crate) fn isolated(&self) -> HostedApps {
        self.beside(SharedHistory::default())
    }

    /// Apps of their own for an agent of the same conversation, whose history they keep files in.
    pub(crate) fn for_subagent(&self) -> HostedApps {
        self.beside(Arc::clone(&self.0.history))
    }

    fn beside(&self, history: SharedHistory) -> HostedApps {
        HostedApps::with(
            self.0.installed.clone(),
            self.0.embedding.clone(),
            self.0.root.clone(),
            self.0.is_confined,
            history,
        )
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
        let apps = apps.iter().filter_map(|app| match inner.is_confined {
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
            recorded(&kit, &owner)
        }));
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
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
        let embed = self.embedding.start()?;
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
            Process::start(app.program(), &embed, &self.root).map_err(failed)?;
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
                    opens_elsewhere: app.is_only_for_agents(),
                },
                link: None,
                _process: process,
                app: app.clone(),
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
        }
        tokio::spawn(follow_pointing(
            Arc::downgrade(self),
            link.clone(),
            kit.to_owned(),
        ));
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
    let turn = Arc::clone(held()?.turns.lock().entry(kit.clone()).or_default());
    let _turn = turn.lock().await;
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
        Err(_) => inner.ended(id),
    }
    answered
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
