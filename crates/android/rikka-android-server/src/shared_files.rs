use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use rikka_android_files::{Folders, Owner, Rules, Subject, Wish};

use crate::System;
use crate::media_store::AUTHORITY;
use crate::packages::Installed;
use crate::storage::SHARED_FOLDER;

pub(crate) const APPS: &str = "Android";
const PRIVATE: [&str; 2] = ["data", "obb"];
const SHOWN: &str = "media";

const MANAGES: &str = "android.permission.MANAGE_EXTERNAL_STORAGE";
const READS: &str = "android.permission.READ_EXTERNAL_STORAGE";
const WRITES: &str = "android.permission.WRITE_EXTERNAL_STORAGE";
const WRITES_UNTIL_SDK: i32 = 30;
const READS_UNTIL_SDK: i32 = 33;

const SOUNDS: [&str; 11] = [
    "aac", "amr", "flac", "m4a", "mid", "mp3", "oga", "ogg", "opus", "wav", "wma",
];
const PICTURES: [&str; 10] = [
    "avif", "bmp", "dng", "gif", "heic", "heif", "jpeg", "jpg", "png", "webp",
];
const FILMS: [&str; 10] = [
    "3gp", "avi", "flv", "m4v", "mkv", "mov", "mp4", "mpeg", "ts", "webm",
];
const MEDIA: [(&str, &[&str]); 3] = [
    ("android.permission.READ_MEDIA_AUDIO", &SOUNDS),
    ("android.permission.READ_MEDIA_IMAGES", &PICTURES),
    ("android.permission.READ_MEDIA_VIDEO", &FILMS),
];

struct SharedFiles(Weak<System>);

/// Whether a folder is hidden or lies in one that is. What it holds is never
/// media, and there may be a lot of it.
pub(crate) fn is_hidden(folder: &Path) -> bool {
    let mut parts = folder.iter();
    parts.any(|part| part.as_encoded_bytes().starts_with(b"."))
}

fn is_worth_a_look(app: &Installed, subject: Subject<'_>) -> bool {
    let folder = match subject.is_folder {
        true => Some(subject.path),
        false => subject.path.parent(),
    };
    !app.provides(AUTHORITY) || !folder.is_some_and(is_hidden)
}

fn may_read(app: &Installed, path: &Path) -> bool {
    if app.is_granted(MANAGES) {
        return true;
    }
    if app.application.target_sdk < READS_UNTIL_SDK {
        return app.is_granted(READS) || app.is_granted(WRITES);
    }
    let Some(kind) = path.extension().and_then(|kind| kind.to_str()) else {
        return false;
    };
    let kind = kind.to_lowercase();
    let known = MEDIA
        .iter()
        .find(|(_, kinds)| kinds.contains(&kind.as_str()));
    known.is_some_and(|(permission, _)| app.is_granted(permission))
}

fn may_write(app: &Installed) -> bool {
    app.is_granted(MANAGES)
        || app.application.target_sdk < WRITES_UNTIL_SDK && app.is_granted(WRITES)
}

fn allows(app: &Installed, subject: Subject<'_>, wish: Wish) -> bool {
    let mut parts = subject.path.iter().map(|part| part.to_str().unwrap_or(""));
    let looks = matches!(wish, Wish::See | Wish::Read);
    if parts.next() == Some(APPS) {
        let (kind, package) = (parts.next(), parts.next());
        return match (kind, package) {
            (_, Some(package)) if package == app.name() => true,
            (Some(kind), Some(_)) if PRIVATE.contains(&kind) => false,
            (Some(SHOWN), Some(_)) => looks && (subject.is_folder || may_read(app, subject.path)),
            (_, Some(_)) => false,
            (_, None) => looks,
        };
    }
    let is_own = subject
        .owner
        .is_some_and(|Owner(package)| package == app.name());
    let is_at_top = subject.path.components().count() < 2;
    match wish {
        _ if is_own => true,
        Wish::See | Wish::Read => subject.is_folder || may_read(app, subject.path),
        Wish::Create => !is_at_top || may_write(app),
        Wish::Write => may_write(app),
    }
}

impl Rules for SharedFiles {
    fn allow(&self, user: u32, subject: Subject<'_>, wish: Wish) -> bool {
        let Some(system) = self.0.upgrade() else {
            return false;
        };
        let packages = system.packages.lock();
        let mut apps = packages.of_user(user);
        apps.any(|app| match app.is_system() {
            true => is_worth_a_look(app, subject),
            false => allows(app, subject, wish),
        })
    }

    fn package_of(&self, user: u32) -> Option<Owner> {
        self.0.upgrade()?.package_of(user).map(Owner)
    }
}

impl System {
    /// Serves the files all apps share from now on.
    pub fn serve_shared_files(self: &Arc<Self>, device: File, folders: Folders) -> io::Result<()> {
        let _ = self.shared_folders.set(folders.clone());
        rikka_android_files::serve(device, folders, SharedFiles(Arc::downgrade(self)))
    }

    pub(crate) fn shared_path(&self, path: &str) -> Option<PathBuf> {
        const NAMES: [&str; 3] = [SHARED_FOLDER, "/sdcard", "/mnt/sdcard"];
        let path = Path::new(path);
        let mut below = NAMES.iter().filter_map(|name| path.strip_prefix(name).ok());
        Some(self.shared_folders.get()?.real(below.next()?))
    }
}
