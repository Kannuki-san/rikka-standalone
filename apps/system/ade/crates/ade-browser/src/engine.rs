use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures_util::StreamExt as _;
use rikka_sync::Mutex;
use rikka_web::{
    Download, DownloadState, Preferences, Profile, Runtime, RuntimeBuilder, RuntimeEvent, Session,
    SessionSettings, WeakRuntime,
};
use tokio::runtime::Runtime as Tokio;

use crate::Told;
use crate::browser::Inner;
use crate::lease::{Lease, Leases};

const WORKERS: usize = 2;
const THREADS: &str = "ade-browser";

type Prepare = dyn Fn(RuntimeBuilder, Preferences) -> RuntimeBuilder + Send + Sync;

/// The agents' Chromium with a profile of its own, shared by every conversation. The first page
/// one of them opens starts it, and it quits once no page is open and nothing downloads.
#[derive(Clone)]
pub struct Engine(Arc<Shared>);

struct Shared {
    tokio: Option<Tokio>,
    folder: Option<PathBuf>,
    downloads: Option<PathBuf>,
    linger: Duration,
    prepare: Box<Prepare>,
    leases: Leases,
    started: Mutex<Started>,
    browsers: Mutex<Vec<Weak<Inner>>>,
}

#[derive(Default)]
struct Started {
    kept: Option<Runtime>,
    last: Option<WeakRuntime>,
}

impl Engine {
    /// Keeps sign-ins in `folder`; without one every start is a blank profile. Before each start
    /// `prepare` settles the builder and the preferences it runs with. Out of use, the engine
    /// stays for `linger` before it quits.
    pub fn new(
        folder: Option<PathBuf>,
        downloads: Option<PathBuf>,
        linger: Duration,
        prepare: impl Fn(RuntimeBuilder, Preferences) -> RuntimeBuilder + Send + Sync + 'static,
    ) -> std::io::Result<Engine> {
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(WORKERS)
            .thread_name(THREADS)
            .enable_all()
            .build()?;
        Ok(Engine(Arc::new(Shared {
            tokio: Some(tokio),
            folder,
            downloads,
            linger,
            prepare: Box::new(prepare),
            leases: Leases::default(),
            started: Mutex::default(),
            browsers: Mutex::default(),
        })))
    }

    pub(crate) fn spawn<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Option<tokio::task::JoinHandle<T>> {
        Some(self.0.tokio.as_ref()?.spawn(work))
    }

    pub(crate) fn serves(&self, browser: &Arc<Inner>) {
        let mut browsers = self.0.browsers.lock();
        browsers.retain(|known| known.strong_count() > 0);
        browsers.push(Arc::downgrade(browser));
    }

    pub(crate) fn lease(&self) -> Lease {
        self.0.leases.lease()
    }

    pub(crate) fn session(&self, settings: SessionSettings) -> Told<Session> {
        self.runtime()?
            .session(settings)
            .map_err(|error| error.to_string())
    }

    fn runtime(&self) -> Told<Runtime> {
        let mut started = self.0.started.lock();
        let last = started.last.as_ref().and_then(WeakRuntime::upgrade);
        let runtime = match last.filter(Runtime::is_running) {
            Some(runtime) if started.kept.is_some() => return Ok(runtime),
            Some(runtime) => runtime,
            None => self.start()?,
        };
        *started = Started {
            kept: Some(runtime.clone()),
            last: Some(runtime.downgrade()),
        };
        self.spawn(rest_unused(
            Arc::downgrade(&self.0),
            self.0.leases.clone(),
            self.0.linger,
        ));
        Ok(runtime)
    }

    fn start(&self) -> Told<Runtime> {
        let profile = self
            .0
            .folder
            .clone()
            .map_or(Profile::Ephemeral, Profile::Persistent);
        let preferences = match &self.0.downloads {
            Some(folder) => Preferences::new().download_folder(folder),
            None => Preferences::new(),
        };
        let builder = Runtime::builder().profile(profile);
        let runtime = (self.0.prepare)(builder, preferences)
            .start()
            .map_err(|error| format!("the browser did not start: {error}"))?;
        if let Some(mut events) = runtime.events() {
            let engine = Arc::downgrade(&self.0);
            self.spawn(async move {
                let mut downloading = HashMap::new();
                while let Some(event) = events.next().await {
                    let Some(engine) = engine.upgrade() else {
                        return;
                    };
                    engine.heard(event, &mut downloading);
                }
            });
        }
        Ok(runtime)
    }
}

async fn rest_unused(engine: Weak<Shared>, leases: Leases, linger: Duration) {
    loop {
        leases.unused_for(linger).await;
        let Some(engine) = engine.upgrade() else {
            return;
        };
        if engine.rest().await {
            return;
        }
    }
}

impl Shared {
    async fn rest(&self) -> bool {
        let kept = {
            let mut started = self.started.lock();
            if self.leases.is_used() {
                return false;
            }
            started.kept.take()
        };
        let browsers: Vec<Arc<Inner>> = {
            let browsers = self.browsers.lock();
            browsers.iter().filter_map(Weak::upgrade).collect()
        };
        for browser in browsers {
            browser.forget_scripts().await;
        }
        drop(kept);
        true
    }

    fn heard(&self, event: RuntimeEvent, downloading: &mut HashMap<String, Lease>) {
        match event {
            RuntimeEvent::Session(request) => request.deny(),
            RuntimeEvent::Download(download) => {
                match download.state {
                    DownloadState::Running => {
                        downloading
                            .entry(download.id.clone())
                            .or_insert_with(|| self.leases.lease());
                    }
                    _ => {
                        downloading.remove(&download.id);
                    }
                }
                self.tell(&download);
            }
            RuntimeEvent::DownloadRemoved(id) => {
                downloading.remove(&id);
            }
            _ => {}
        }
    }

    fn tell(&self, download: &Download) {
        let told = match (download.state, &download.path) {
            (DownloadState::Finished, Some(path)) => format!("downloaded {}", path.display()),
            (DownloadState::Failed, _) => format!("the download of {} failed", download.uri),
            _ => return,
        };
        if let Some(session) = &download.session
            && let Some(browser) = self.browser_of(session)
        {
            browser.note(told);
        }
    }

    fn browser_of(&self, session: &Session) -> Option<Arc<Inner>> {
        self.browsers
            .lock()
            .iter()
            .filter_map(Weak::upgrade)
            .find(|browser| browser.holds(session))
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        if let Some(tokio) = self.tokio.take() {
            tokio.shutdown_background();
        }
    }
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Engine")
            .field(
                "folder",
                &self.0.folder.as_deref().map(Path::display).is_some(),
            )
            .field("running", &self.0.started.lock().kept.is_some())
            .finish_non_exhaustive()
    }
}
