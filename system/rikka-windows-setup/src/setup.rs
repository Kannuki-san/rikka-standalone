use std::sync::Arc;
use std::time::Duration;

use futures_channel::mpsc::UnboundedSender;
use rikka_nt_provision::service::{ACTION, Report};
use rikka_nt_setup::{Job, Order, Release};
use rikka_sync::Mutex;
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, fdo, interface};

use rikka_nt_home::Bases;

const HOLDERS: usize = 2;
const AUTHORIZATION_TIMEOUT: Duration = Duration::from_secs(300);

pub(crate) type Current = Arc<Mutex<Option<Arc<Job>>>>;

#[derive(Clone, Default)]
pub(crate) struct Answering(Arc<()>);

impl Answering {
    pub(crate) fn is_over(&self) -> bool {
        Arc::strong_count(&self.0) <= HOLDERS
    }
}

pub(crate) struct Setup {
    pub(crate) answering: Answering,
    pub(crate) current: Current,
    pub(crate) started: UnboundedSender<Arc<Job>>,
}

async fn may(connection: &Connection, header: &Header<'_>) -> fdo::Result<bool> {
    rikka_bus::polkit::authorize(connection, header.sender(), ACTION, AUTHORIZATION_TIMEOUT)
        .await
        .map_err(|error| fdo::Error::AuthFailed(error.to_string()))
}

#[interface(name = "os.rikka.WindowsSetup1")]
impl Setup {
    async fn prepare(
        &self,
        language: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<bool> {
        let _answering = self.answering.clone();
        if !may(connection, &header).await? {
            return Ok(false);
        }
        let mut current = self.current.lock();
        if current.is_none() {
            let job = Arc::new(Job::start(Order {
                release: Release::in_language(language),
                bases: Bases::shared(),
            }));
            *current = Some(job.clone());
            self.started
                .unbounded_send(job)
                .map_err(|error| fdo::Error::Failed(error.to_string()))?;
        }
        Ok(true)
    }

    async fn cancel(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<()> {
        let _answering = self.answering.clone();
        if may(connection, &header).await?
            && let Some(job) = &*self.current.lock()
        {
            job.cancel();
        }
        Ok(())
    }

    #[zbus(signal)]
    pub(crate) async fn changed(emitter: &SignalEmitter<'_>, report: Report) -> zbus::Result<()>;
}
