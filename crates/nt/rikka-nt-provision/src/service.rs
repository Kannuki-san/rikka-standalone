//! What the service and those who ask it say to each other.

use std::time::Duration;

use rikka_nt_setup::Phase;
use serde::{Deserialize, Serialize};
use zbus::{Type, proxy};

use crate::failure::Failure;
use crate::step::{Progress, Step};

pub const SERVICE: &str = "os.rikka.WindowsSetup1";
pub const OBJECT: &str = "/os/rikka/WindowsSetup1";
pub const ACTION: &str = "os.rikka.windows-setup";

const RUNNING: u8 = 0;
const DONE: u8 = 1;
const DOWNLOAD: u8 = 2;
const CHANGED: u8 = 3;
const SPACE: u8 = 4;
const BUSY: u8 = 5;
const CANCELLED: u8 = 6;
const REFUSED: u8 = 7;
const OTHER: u8 = 8;
const UNKNOWN_TIME: i64 = -1;

/// A [`Step`] as it travels.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct Report {
    kind: u8,
    phase: u8,
    bytes: (u64, u64),
    remaining: i64,
    reason: String,
}

impl From<&Step> for Report {
    fn from(step: &Step) -> Self {
        let mut report = Self {
            kind: RUNNING,
            phase: 0,
            bytes: (0, 0),
            remaining: UNKNOWN_TIME,
            reason: String::new(),
        };
        report.kind = match step {
            Step::Running(progress) => {
                report.phase = match progress.phase {
                    Phase::Preparing => 0,
                    Phase::Copying => 1,
                    Phase::Finishing => 2,
                };
                report.bytes = (progress.done, progress.total);
                let remaining = progress.remaining.map(|left| left.as_secs());
                report.remaining = remaining.map_or(UNKNOWN_TIME, u64::cast_signed);
                RUNNING
            }
            Step::Done => DONE,
            Step::Failed(failure) => match failure {
                Failure::Download => DOWNLOAD,
                Failure::Changed => CHANGED,
                Failure::Space { needed, free } => {
                    report.bytes = (*needed, *free);
                    SPACE
                }
                Failure::Busy => BUSY,
                Failure::Cancelled => CANCELLED,
                Failure::Refused => REFUSED,
                Failure::Other(reason) => {
                    reason.clone_into(&mut report.reason);
                    OTHER
                }
            },
        };
        report
    }
}

impl From<Report> for Step {
    fn from(report: Report) -> Self {
        let (first, second) = report.bytes;
        let failure = match report.kind {
            RUNNING => {
                let remaining = u64::try_from(report.remaining).ok();
                return Self::Running(Progress {
                    phase: match report.phase {
                        0 => Phase::Preparing,
                        1 => Phase::Copying,
                        _ => Phase::Finishing,
                    },
                    done: first,
                    total: second,
                    remaining: remaining.map(Duration::from_secs),
                });
            }
            DONE => return Self::Done,
            DOWNLOAD => Failure::Download,
            CHANGED => Failure::Changed,
            SPACE => Failure::Space {
                needed: first,
                free: second,
            },
            BUSY => Failure::Busy,
            CANCELLED => Failure::Cancelled,
            REFUSED => Failure::Refused,
            _ => Failure::Other(report.reason),
        };
        Self::Failed(failure)
    }
}

#[proxy(
    interface = "os.rikka.WindowsSetup1",
    default_service = "os.rikka.WindowsSetup1",
    default_path = "/os/rikka/WindowsSetup1"
)]
pub trait WindowsSetup {
    /// Installs Windows in a language unless it is there or on its way, and
    /// returns whether the caller may.
    fn prepare(&self, language: &str) -> zbus::Result<bool>;

    /// Breaks an installation off, which the next one goes on with.
    fn cancel(&self) -> zbus::Result<()>;

    #[zbus(signal)]
    fn changed(&self, report: Report) -> zbus::Result<()>;
}
