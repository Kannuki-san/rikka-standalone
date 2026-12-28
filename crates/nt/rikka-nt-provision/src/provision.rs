use std::convert::Infallible;
use std::sync::Arc;

use futures_util::future::{Either, select};
use futures_util::{Stream, StreamExt as _, stream};
use rikka_nt_home::Bases;
use rikka_nt_setup::{Job, Order, Release};
use rikka_worker::{Observable, Stop, Worker};
use zbus::Connection;

use crate::failure::Failure;
use crate::service::WindowsSetupProxy;
use crate::step::{Progress, Step};

const THREAD_NAME: &str = "rikka-nt-provision";

#[derive(Clone, Debug)]
struct Cancel {
    wanted: Observable<bool>,
}

impl Stop for Cancel {
    fn stop(&self) {
        self.wanted.set(true);
    }
}

impl Cancel {
    async fn wait(&self) {
        let mut changes = std::pin::pin!(self.wanted.changes());
        while !self.wanted.get() {
            if changes.next().await.is_none() {
                std::future::pending::<()>().await;
            }
        }
    }
}

/// Windows on its way. It is broken off when this is dropped, and what is there
/// by then spares the next one work.
#[derive(Debug)]
pub struct Provision {
    step: Observable<Step>,
    worker: Option<Worker<Cancel>>,
}

fn is_absent(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::FDO(error) => matches!(
            **error,
            zbus::fdo::Error::ServiceUnknown(_) | zbus::fdo::Error::NameHasNoOwner(_)
        ),
        zbus::Error::MethodError(..) => false,
        _ => true,
    }
}

async fn follow(
    steps: impl Stream<Item = Step>,
    step: &Observable<Step>,
    cancel: &Cancel,
    stop: impl AsyncFnOnce() -> zbus::Result<()>,
) -> zbus::Result<()> {
    let mut steps = std::pin::pin!(steps);
    let mut stop = Some(stop);
    loop {
        let next = if stop.is_none() {
            steps.next().await
        } else {
            match select(steps.next(), std::pin::pin!(cancel.wait())).await {
                Either::Left((next, _)) => next,
                Either::Right(((), _)) => {
                    if let Some(stop) = stop.take() {
                        stop().await?;
                    }
                    continue;
                }
            }
        };
        let now = next.unwrap_or_else(|| {
            let reason = "the installation went away".to_owned();
            Step::Failed(Failure::Other(reason))
        });
        let is_last = now.is_last();
        step.set(now);
        if is_last {
            return Ok(());
        }
    }
}

async fn ask(language: &str, step: &Observable<Step>, cancel: &Cancel) -> zbus::Result<()> {
    let connection = Connection::system().await?;
    let service = WindowsSetupProxy::new(&connection).await?;
    let changes = service.receive_changed().await?;
    if !service.prepare(language).await? {
        step.set(Step::Failed(Failure::Refused));
        return Ok(());
    }
    let steps = changes.map(|change| match change.args() {
        Ok(change) => Step::from(change.report),
        Err(error) => Step::Failed(Failure::Other(error.to_string())),
    });
    follow(steps, step, cancel, async || service.cancel().await).await
}

async fn install(
    language: &str,
    own: Bases,
    step: &Observable<Step>,
    cancel: &Cancel,
) -> zbus::Result<()> {
    let job = Job::start(Order {
        release: Release::in_language(language),
        bases: own,
    });
    let steps = job.updates().map(|status| Step::from(&status));
    follow(steps, step, cancel, async || {
        job.cancel();
        Ok(())
    })
    .await
}

impl Provision {
    /// Gets Windows in a language, for the machine or else into `own`.
    #[must_use]
    pub fn start(language: &str, own: Bases) -> Self {
        let step = Observable::new(Step::Running(Progress::FIRST));
        let cancel = Cancel {
            wanted: Observable::new(false),
        };
        let language: Arc<str> = Arc::from(language);
        let (told, stopped) = (step.clone(), cancel.clone());
        let worker = Worker::spawn(THREAD_NAME, cancel, move || {
            Ok::<_, Infallible>(move || {
                zbus::block_on(async {
                    let mut done = ask(&language, &told, &stopped).await;
                    if let Err(error) = &done
                        && is_absent(error)
                    {
                        tracing::debug!(%error, "no service installs Windows");
                        done = install(&language, own, &told, &stopped).await;
                    }
                    if let Err(error) = done {
                        told.set(Step::Failed(Failure::Other(error.to_string())));
                    }
                });
            })
        });
        let worker = worker
            .inspect_err(|error| step.set(Step::Failed(Failure::Other(error.to_string()))))
            .ok();
        Self { step, worker }
    }

    /// How it stands now, and then every change of that.
    pub fn updates(&self) -> impl Stream<Item = Step> + Send + 'static + use<> {
        let changes = self.step.changes();
        stream::once(std::future::ready(self.step.get())).chain(changes)
    }

    pub fn cancel(&self) {
        if let Some(worker) = &self.worker {
            worker.stop();
        }
    }
}
