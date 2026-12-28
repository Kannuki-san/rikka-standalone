use std::fs::File;
use std::io::{self, Write};
use std::time::Duration;

use rikka_nt_abi::NtStatus;
use rustix::event::{PollFd, PollFlags, poll};

use crate::objects::{Event, Name};
use crate::services::available_memory;
use crate::session::Session;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Supply {
    Low,
    Middling,
    High,
}

impl Supply {
    fn of(available: u64, total: u64) -> Self {
        const SHARE: u64 = 64;
        const LEAST: u64 = 64 << 20;
        const MOST: u64 = 1 << 30;
        const PLENTY: u64 = 3;
        let low = (total / SHARE).clamp(LEAST, MOST);
        if available < low {
            Self::Low
        } else if available < low * PLENTY {
            Self::Middling
        } else {
            Self::High
        }
    }

    fn now() -> Self {
        let (available, total) = available_memory();
        Self::of(available, total)
    }

    fn tell(self) -> Result<(), NtStatus> {
        for (condition, is_met) in [
            ("LowMemoryCondition", self == Self::Low),
            ("HighMemoryCondition", self == Self::High),
        ] {
            let name = Name::absolute(format!("\\KernelObjects\\{condition}"));
            let object = Session::current().namespace.open(&name)?;
            let event = object.expect::<Event>()?;
            if is_met {
                event.set()?;
            } else {
                event.reset()?;
            }
        }
        Ok(())
    }
}

fn open_trigger() -> io::Result<File> {
    const STALLED: &[u8] = b"some 100000 2000000\0";
    let mut trigger = File::options()
        .read(true)
        .write(true)
        .open("/proc/pressure/memory")?;
    trigger.write_all(STALLED)?;
    Ok(trigger)
}

fn watch(trigger: &File) -> io::Result<()> {
    const RECOVERY_CHECK: Duration = Duration::from_secs(1);
    let mut told = Supply::High;
    loop {
        if told == Supply::High {
            let mut files = [PollFd::new(trigger, PollFlags::PRI)];
            poll(&mut files, None)?;
        } else {
            std::thread::sleep(RECOVERY_CHECK);
        }
        let supply = Supply::now();
        if supply != told {
            supply
                .tell()
                .map_err(|status| io::Error::other(status.to_string()))?;
            told = supply;
        }
    }
}

pub(crate) fn start() -> io::Result<()> {
    let trigger = open_trigger()?;
    let watcher = std::thread::Builder::new().name("rikka-nt-memory".into());
    rikka_nt_shared::spawn(watcher, move || {
        if let Err(error) = watch(&trigger) {
            tracing::warn!("failed to watch memory: {error}");
        }
    })
    .map(drop)
}
