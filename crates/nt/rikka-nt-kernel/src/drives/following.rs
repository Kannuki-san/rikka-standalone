use std::fs::File;
use std::io;
use std::path::Path;

use rikka_mounts::Mount;
use rustix::event::{PollFd, PollFlags, poll};

use super::Drives;
use crate::session::Session;
use crate::subsystem::Presence;

fn wanted_mounts() -> Vec<Mount> {
    const FOLDERS: [&str; 3] = ["/run/media", "/media", "/mnt"];
    let is_wanted = |mount: &Mount| {
        let is_below = |folder: &str| mount.at.starts_with(Path::new(folder));
        mount.is_storage() && FOLDERS.into_iter().any(is_below)
    };
    rikka_mounts::mounts()
        .into_iter()
        .filter(is_wanted)
        .collect()
}

pub(super) fn announce(letter: char, presence: Presence) {
    if let Some(subsystem) = &Session::current().subsystem {
        subsystem.volume_changed(letter, presence);
    }
}

impl Drives {
    fn look(&self) {
        let session = Session::current();
        for (drive, presence) in self.take_over(&wanted_mounts(), &session.namespace) {
            tracing::info!(letter = %drive.letter, ?presence, "drive changed");
            session.hardware.volume_changed(&drive, presence);
            announce(drive.letter, presence);
        }
    }
}

pub(crate) fn follow() -> io::Result<()> {
    let table = File::open("/proc/self/mounts")?;
    let session = Session::current();
    session
        .drives
        .take_over(&wanted_mounts(), &session.namespace);
    let follower = std::thread::Builder::new().name("rikka-nt-drives".into());
    rikka_nt_shared::spawn(follower, move || {
        let _shared = rikka_nt_shared::Private::leave();
        loop {
            let mut files = [PollFd::new(&table, PollFlags::PRI)];
            if let Err(error) = poll(&mut files, None) {
                tracing::warn!("failed to follow drives: {error}");
                return;
            }
            Session::current().drives.look();
        }
    })
    .map(drop)
}
