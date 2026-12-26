use std::time::Duration;

use async_io::Timer;
use futures_channel::mpsc;
use futures_util::StreamExt as _;
use futures_util::future::{Either, select};
use rikka_nt_provision::Step;
use rikka_nt_provision::service::{OBJECT, Report, SERVICE};
use zbus::connection::Builder;
use zbus::object_server::SignalEmitter;

use crate::error::{Error, Result};
use crate::setup::{Answering, Current, Setup};

const PATIENCE: Duration = Duration::from_secs(60);

pub(crate) async fn run() -> Result<()> {
    let current = Current::default();
    let answering = Answering::default();
    let (started, mut jobs) = mpsc::unbounded();
    let setup = Setup {
        answering: answering.clone(),
        current: current.clone(),
        started,
    };
    let connection = Builder::system()
        .name(SERVICE)
        .serve_at(OBJECT, setup)
        .build()
        .await
        .map_err(Error::Serve)?;
    let emitter = SignalEmitter::new(&connection, OBJECT).map_err(Error::Serve)?;
    loop {
        let job = match select(jobs.next(), Timer::after(PATIENCE)).await {
            Either::Left((Some(job), _)) => job,
            Either::Right(_) if !answering.is_over() => continue,
            Either::Left((None, _)) | Either::Right(_) => return Ok(()),
        };
        let mut updates = Box::pin(job.updates());
        while let Some(status) = updates.next().await {
            let step = Step::from(&status);
            if step.is_last() {
                current.lock().take();
            }
            Setup::changed(&emitter, Report::from(&step))
                .await
                .map_err(Error::Tell)?;
            if step.is_last() {
                tracing::info!(?step, "installation ended");
                break;
            }
        }
    }
}
