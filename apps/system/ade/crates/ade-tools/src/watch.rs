use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ade_changes::{ChangeSet, Standing, Tracking};
use rikka_file_edit::History;
use rikka_sync::Mutex;
use tokio::runtime::Handle;

use crate::secrets::Secrets;
use crate::shell::{KillOnDrop, Running};

static WATCHED: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub(crate) struct Watch {
    id: u64,
    tracking: Arc<Mutex<Option<Tracking>>>,
    told: Arc<Mutex<ChangeSet>>,
    secrets: Secrets,
}

impl Watch {
    pub(crate) fn new(secrets: Secrets) -> Watch {
        Watch {
            id: WATCHED.fetch_add(1, Ordering::Relaxed),
            tracking: Arc::default(),
            told: Arc::default(),
            secrets,
        }
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) async fn begin(
        &self,
        folder: PathBuf,
        command: String,
        standing: Standing,
        history: Option<History>,
    ) {
        let begun = tokio::task::spawn_blocking(move || {
            Tracking::begin(&folder, &command, standing, history.as_ref())
        });
        match begun.await {
            Ok(tracking) => *self.tracking.lock() = Some(tracking),
            Err(error) => tracing::warn!(%error, "failed to follow what a command changes"),
        }
    }

    pub(crate) async fn sent_to_background(&self) -> ChangeSet {
        let tracking = Arc::clone(&self.tracking);
        let changes = self
            .looked(move || tracking.lock().as_ref()?.send_to_background())
            .await
            .unwrap_or_default();
        self.told.lock().clone_from(&changes);
        changes
    }

    pub(crate) async fn ended(&self) -> Option<ChangeSet> {
        let tracking = self.tracking.lock().take()?;
        self.looked(move || tracking.finish()).await
    }

    pub(crate) async fn ended_later(&self) -> Option<ChangeSet> {
        let changes = self.ended().await?;
        (changes != *self.told.lock()).then_some(changes)
    }

    async fn looked(
        &self,
        look: impl FnOnce() -> Option<ChangeSet> + Send + 'static,
    ) -> Option<ChangeSet> {
        let masks = self.secrets.masks();
        let looked =
            tokio::task::spawn_blocking(move || look().map(|changes| masks.mask_changes(changes)));
        looked
            .await
            .inspect_err(|error| tracing::warn!(%error, "failed to look at what a command changed"))
            .ok()?
    }
}

pub(crate) struct GiveUpOnDrop {
    kill: KillOnDrop,
    held: Option<(Running, Watch)>,
}

impl GiveUpOnDrop {
    pub(crate) fn new(running: &Running, watch: &Watch) -> GiveUpOnDrop {
        GiveUpOnDrop {
            kill: KillOnDrop::new(running),
            held: Some((running.clone(), watch.clone())),
        }
    }

    pub(crate) fn disarm(&mut self) {
        self.kill.disarm();
        self.held = None;
    }
}

impl Drop for GiveUpOnDrop {
    fn drop(&mut self) {
        let (Some((running, watch)), Ok(runtime)) = (self.held.take(), Handle::try_current())
        else {
            return;
        };
        runtime.spawn(async move {
            running.wait_exit().await;
            let _unseen = watch.ended().await;
        });
    }
}
