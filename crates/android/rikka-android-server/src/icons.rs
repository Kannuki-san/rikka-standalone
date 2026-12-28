use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use rikka_android_root::SYSTEM;
use rikka_sync::Mutex;

use crate::packages::Installed;
use crate::{Start, System};

const FOLDER: &str = "system/icons";
const PROGRAM: &str = "/system/bin/app_process64";
const CLASSES: &str = "-Djava.class.path=/system/framework/rikka.jar";
const CLASS: &str = "sh.rikka.Icons";
const SIZE: &str = "256";

impl System {
    fn icon_path(&self, package: &str) -> PathBuf {
        self.place.data.join(FOLDER).join(format!("{package}.png"))
    }

    /// The picture of an app, if one has been drawn.
    pub(crate) fn icon_file(&self, package: &str) -> Option<PathBuf> {
        Some(self.icon_path(package)).filter(|file| file.exists())
    }

    fn has_icon(&self, app: &Installed) -> bool {
        let drawn = fs::metadata(self.icon_path(app.name())).and_then(|file| file.modified());
        let since = drawn
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok());
        since.is_some_and(|since| since.as_millis() as i64 >= app.updated_at())
    }

    /// Lets Android draw the pictures that are missing. The desktop hears of it
    /// when they are there.
    pub(crate) fn draw_icons(&self) {
        let missing: Vec<_> = {
            let packages = self.packages.lock();
            let own = packages.all().filter(|app| !app.is_system());
            let missing = own.filter(|app| app.launched().is_some() && !self.has_icon(app));
            missing.map(|app| app.name().to_owned()).collect()
        };
        if missing.is_empty() {
            return self.apps_changed();
        }
        let folder = self.place.data.join(FOLDER);
        if let Err(error) = fs::create_dir_all(&folder) {
            tracing::warn!(%error, "failed to make the folder for icons");
            return self.apps_changed();
        }
        let arguments = [CLASSES, "/system/bin", CLASS, "/data/system/icons", SIZE];
        let arguments = arguments.map(str::to_owned).into_iter().chain(missing);
        let started = self.keeper.start(Start {
            user: SYSTEM,
            groups: Vec::new(),
            program: PROGRAM.to_owned(),
            arguments: arguments.collect(),
        });
        match started {
            Ok(process) => *self.drawing.lock() = Some(process),
            Err(error) => {
                tracing::warn!(%error, "failed to draw icons");
                self.apps_changed();
            }
        }
    }

    pub(crate) fn icons_drawn(&self, process: i32) {
        if self
            .drawing
            .lock()
            .take_if(|known| *known == process)
            .is_some()
        {
            self.apps_changed();
        }
    }

    pub(crate) fn forget_icon(&self, package: &str) {
        match fs::remove_file(self.icon_path(package)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::warn!(%error, package, "failed to remove icon");
            }
            _ => {}
        }
    }

    /// Calls `hear` whenever other apps are there or they look different, and
    /// now if some have to be drawn first.
    pub fn follow_apps(&self, hear: impl Fn() + Send + Sync + 'static) {
        *self.apps_listener.0.lock() = Some(Arc::new(hear));
        self.draw_icons();
    }

    pub(crate) fn apps_changed(&self) {
        let listener = self.apps_listener.0.lock().clone();
        if let Some(hear) = listener {
            hear();
        }
    }
}

/// Who hears of other apps.
#[derive(Default)]
pub(crate) struct AppsListener(Mutex<Option<Arc<dyn Fn() + Send + Sync>>>);

impl std::fmt::Debug for AppsListener {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AppsListener")
            .finish_non_exhaustive()
    }
}
