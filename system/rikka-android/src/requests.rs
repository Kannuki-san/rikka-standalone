use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;

use rikka_android_server::System;
use rikka_android_session::Request;
use serde::Serialize;
use serde_json::Value;

use crate::session::Happening;
use crate::explain;

/// Does what the person wants through other programs.
#[derive(Debug)]
pub(crate) struct Requests {
    system: Arc<System>,
    open: AtomicUsize,
    change: Sender<Happening>,
}

fn value(outcome: Result<impl Serialize, rikka_android_server::Error>) -> Result<Value, String> {
    let outcome = outcome.map_err(|error| explain(&error))?;
    serde_json::to_value(outcome).map_err(|error| explain(&error))
}

impl Requests {
    pub(crate) fn new(system: Arc<System>, change: Sender<Happening>) -> Self {
        Self {
            system,
            open: AtomicUsize::new(0),
            change,
        }
    }

    /// Whether some are not answered yet.
    pub(crate) fn are_open(&self) -> bool {
        self.open.load(Ordering::Relaxed) > 0
    }

    pub(crate) fn answer(&self, request: Request) -> Result<Value, String> {
        self.open.fetch_add(1, Ordering::Relaxed);
        let happening = match &request {
            Request::Stop { package: None } => Happening::Stopped,
            _ => Happening::Changed,
        };
        let answer = self.perform(request);
        self.open.fetch_sub(1, Ordering::Relaxed);
        if self.change.send(happening).is_err() {
            tracing::debug!("session is over already");
        }
        answer
    }

    fn perform(&self, request: Request) -> Result<Value, String> {
        let system = &self.system;
        match request {
            Request::Apps => value(Ok(system.apps())),
            Request::Inspect { file } => value(system.inspect(&file)),
            Request::Install { file } => value(system.install(&file)),
            Request::Uninstall { package } => value(system.uninstall(&package)),
            Request::Open { package } => value(system.open(&package)),
            Request::OpenFiles { package, files } => value(system.open_files(&package, &files)),
            Request::OpenAddress { address } => value(system.open_address(&address)),
            Request::Permissions { package } => value(system.permissions(&package)),
            Request::Grant {
                package,
                permission,
                is_granted,
            } => value(system.grant(&package, &permission, is_granted)),
            Request::Stop { package } => {
                system.stop(package.as_deref());
                Ok(Value::Null)
            }
        }
    }
}
