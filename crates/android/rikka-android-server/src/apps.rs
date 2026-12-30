use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rikka_android_binder::Caller;
use rikka_android_package::Contents;
use rikka_android_session::{App, Candidate, Permission};
use rikka_android_types::{ActivityInfo, Bundle, ComponentName, Intent, Uri, Variant};
use tempfile::TempDir;

use crate::activity_task_manager::{Beginning, NEW_TASK};
use crate::drafts::Draft;
use crate::packages::{
    ANY_USER_GRANT, Examined, Installed, TRANSLATED_PROCESSOR, is_asked_for, label, make_folders,
    remove_folders,
};
use crate::questions::is_special;
use crate::{Error, Result, System};

pub(crate) const MAIN: &str = "android.intent.action.MAIN";
const LAUNCHER: &str = "android.intent.category.LAUNCHER";
const VIEW: &str = "android.intent.action.VIEW";
const DEFAULT: &str = "android.intent.category.DEFAULT";
const BROWSABLE: &str = "android.intent.category.BROWSABLE";
const PACKAGE_ADDED: &str = "android.intent.action.PACKAGE_ADDED";
const PACKAGE_REMOVED: &str = "android.intent.action.PACKAGE_REMOVED";
const UID_EXTRA: &str = "android.intent.extra.UID";
const COMMON_SCHEMES: [&str; 7] = ["http", "https", "mailto", "file", "content", "tel", "sms"];

const USUAL_TYPES: [&str; 25] = [
    "audio/aac",
    "audio/flac",
    "audio/mp4",
    "audio/mpeg",
    "audio/ogg",
    "audio/opus",
    "audio/x-wav",
    "image/avif",
    "image/bmp",
    "image/gif",
    "image/heif",
    "image/jpeg",
    "image/png",
    "image/svg+xml",
    "image/tiff",
    "image/webp",
    "text/html",
    "text/markdown",
    "text/plain",
    "video/mp4",
    "video/mpeg",
    "video/quicktime",
    "video/webm",
    "video/x-matroska",
    "video/x-msvideo",
];

struct Unpacked {
    _folder: TempDir,
    contents: Contents,
}

const ANYTHING: &str = "application/octet-stream";

fn has(texts: Option<&[Option<String>]>, wanted: &str) -> bool {
    let mut texts = texts.unwrap_or_default().iter().flatten();
    texts.any(|text| text == wanted)
}

impl Installed {
    pub(crate) fn launched(&self) -> Option<&ActivityInfo> {
        let activities = self.manifest.activities.iter();
        let found = activities
            .filter(|activity| self.is_enabled(&activity.info.component))
            .find(|activity| {
                activity.filters.iter().any(|filter| {
                    has(Some(&filter.actions), MAIN) && has(filter.categories.as_deref(), LAUNCHER)
                })
            })?;
        Some(&found.info)
    }

    fn file_types(&self) -> Vec<String> {
        let filters = self.manifest.activities.iter();
        let filters = filters
            .filter(|activity| activity.info.component.is_exported)
            .flat_map(|activity| &activity.filters)
            .filter(|filter| {
                has(Some(&filter.actions), VIEW) && has(filter.categories.as_deref(), DEFAULT)
            });
        let named = filters.flat_map(|filter| filter.types.iter().flatten().flatten());
        let mut types: Vec<_> = named
            .flat_map(|name| match name.split_once('/') {
                Some((group, "*")) => Vec::from_iter(
                    USUAL_TYPES
                        .into_iter()
                        .filter(|usual| usual.split('/').next() == Some(group)),
                ),
                Some(_) => vec![name.as_str()],
                None => Vec::from_iter(
                    USUAL_TYPES
                        .into_iter()
                        .filter(|usual| usual.split('/').next() == Some(name)),
                ),
            })
            .filter(|name| {
                !name.contains('*') && !name.starts_with("vnd.android") && *name != ANYTHING
            })
            .map(str::to_owned)
            .collect();
        types.sort_unstable();
        types.dedup();
        types
    }

    pub(crate) fn schemes(&self) -> impl Iterator<Item = &str> {
        let filters = self.manifest.activities.iter();
        filters
            .flat_map(|activity| &activity.filters)
            .filter(|filter| {
                has(Some(&filter.actions), VIEW) && has(filter.categories.as_deref(), BROWSABLE)
            })
            .flat_map(|filter| filter.schemes.iter().flatten().flatten())
            .map(String::as_str)
            .filter(|scheme| !scheme.is_empty() && !COMMON_SCHEMES.contains(scheme))
    }
}

impl System {
    pub(crate) fn knows_host(&self, info: &ActivityInfo, address: &Uri) -> bool {
        let item = &info.component.item;
        let Some(host) = address.host() else {
            return false;
        };
        let packages = self.packages.lock();
        let app = item
            .package_name
            .as_deref()
            .and_then(|name| packages.get(name));
        let activities = app.map(|app| app.manifest.activities.iter());
        activities
            .into_iter()
            .flatten()
            .filter(|activity| activity.info.component.item.name == item.name)
            .flat_map(|activity| &activity.filters)
            .flat_map(|filter| &filter.hosts)
            .any(|known| known.matches(host))
    }

    fn describe(&self, app: &Installed) -> App {
        let name = app.name();
        let label = app.label(&self.device.lock());
        let is_running = self
            .state
            .lock()
            .processes
            .all()
            .any(|(_, process)| process.package() == name);
        App {
            package: name.to_owned(),
            label: label.unwrap_or_else(|| name.to_owned()),
            version: app.manifest.version_name.clone(),
            icon: self.icon_file(name),
            is_running,
            types: app.file_types(),
            is_translated: app.application.primary_abi.as_deref() == Some(TRANSLATED_PROCESSOR),
            google: app.google(),
        }
    }

    pub(crate) fn installed(&self, package: &str) -> Result<Arc<Installed>> {
        let packages = self.packages.lock();
        let app = packages.get(package).cloned();
        app.ok_or_else(|| Error::NotInstalled(package.to_owned()))
    }

    pub(crate) fn own_apps(&self) -> Vec<Arc<Installed>> {
        let packages = self.packages.lock();
        let own = packages.all().filter(|app| !app.is_system());
        own.cloned().collect()
    }

    /// The apps the person has installed.
    pub fn apps(&self) -> Vec<App> {
        let mut apps: Vec<_> = self
            .own_apps()
            .iter()
            .map(|app| self.describe(app))
            .collect();
        apps.sort_by_key(|app| app.label.to_lowercase());
        apps
    }

    /// The apps an icon opens.
    pub fn launched_apps(&self) -> Vec<App> {
        let own = self.own_apps();
        let launched = own.iter().filter(|app| app.launched().is_some());
        launched.map(|app| self.describe(app)).collect()
    }

    /// The schemes of all addresses that only the person's apps understand.
    pub fn schemes(&self) -> Vec<String> {
        let own = self.own_apps();
        let mut schemes: Vec<_> = own
            .iter()
            .flat_map(|app| app.schemes().map(str::to_owned))
            .collect();
        schemes.sort_unstable();
        schemes.dedup();
        schemes
    }

    /// What a package file would install, or why it cannot.
    pub fn inspect(&self, file: &Path) -> Result<Candidate> {
        let device = self.device.lock().clone();
        let unpacked = self.unpack(&[file.to_owned()])?;
        let packages = &unpacked.contents.packages;
        let examined = Examined::of(packages, &device)?;
        self.packages.lock().check(&examined)?;
        let package = &examined.files;
        let manifest = package.manifest();
        let before = self.packages.lock().get(&manifest.package).cloned();
        let mut permissions: Vec<_> = {
            let packages = self.packages.lock();
            let requested = manifest.requested_permissions.iter();
            let is_asked = |name: &&String| packages.permission(name).is_some_and(is_asked_for);
            requested.filter(is_asked).cloned().collect()
        };
        for name in &mut permissions {
            *name = self.permission_label(name);
        }
        permissions.sort_unstable();
        permissions.dedup();
        Ok(Candidate {
            package: manifest.package.clone(),
            label: label(&manifest.application, package.resources(), &device)
                .unwrap_or_else(|| manifest.package.clone()),
            version: manifest.version_name.clone(),
            installed: before.map(|app| app.manifest.version_name.clone().unwrap_or_default()),
            permissions,
        })
    }

    /// Installs the app that package files make up, or updates it.
    pub fn install(self: &Arc<Self>, files: &[PathBuf]) -> Result<App> {
        let unpacked = self.unpack(files)?;
        let draft = self.draft(&unpacked.contents.packages)?;
        let app = self.install_draft(draft, None)?;
        self.share_expansions(app.name(), &unpacked.contents.expansions)?;
        Ok(self.describe(&app))
    }

    pub(crate) fn install_draft(
        self: &Arc<Self>,
        draft: Draft,
        installer: Option<&str>,
    ) -> Result<Arc<Installed>> {
        let _alone = self.installations.changes.lock();
        let user = {
            let mut packages = self.packages.lock();
            packages.check(&draft.examined)?;
            packages.user_of(draft.package())
        };
        make_folders(&*self.keeper, draft.package(), user)?;
        let app = self.packages.lock().install(&draft, installer)?;
        drop(draft);
        self.stop(Some(app.name()));
        self.sound_permissions_changed();
        self.draw_icons();
        self.package_changed(PACKAGE_ADDED, app.name(), app.user());
        Ok(app)
    }

    fn unpack(&self, files: &[PathBuf]) -> Result<Unpacked> {
        let folder = self.work_folder()?;
        let mut contents = Contents::default();
        for file in files {
            let found = rikka_android_package::unpack(file, folder.path())?;
            contents.packages.extend(found.packages);
            contents.expansions.extend(found.expansions);
        }
        Ok(Unpacked {
            contents,
            _folder: folder,
        })
    }

    fn share_expansions(&self, package: &str, files: &[PathBuf]) -> Result<()> {
        if files.is_empty() {
            return Ok(());
        }
        let folder = self.place.data.join("media/0/Android/obb").join(package);
        fs::create_dir_all(&folder)?;
        for file in files {
            fs::copy(file, folder.join(file.file_name().unwrap_or_default()))?;
        }
        Ok(())
    }

    fn package_changed(self: &Arc<Self>, action: &str, package: &str, user: u32) {
        let mut intent = Intent::new(action);
        intent.data = Some(Uri(format!("package:{package}")));
        intent.extras = Some(Bundle::new().with(UID_EXTRA, Variant::Int(user as i32)));
        let system = Caller {
            process: Self::PROCESS,
            user: ANY_USER_GRANT,
        };
        self.broadcast(system, &intent, None, None);
    }

    /// Removes an app and all it has stored.
    pub fn uninstall(self: &Arc<Self>, package: &str) -> Result<()> {
        let user = self.installed(package)?.user();
        self.stop(Some(package));
        let _alone = self.installations.changes.lock();
        self.packages.lock().remove(package)?;
        let files = remove_folders(&self.place.data, &*self.keeper, package);
        let keys = self.keys.forget(user);
        self.alarms.forget_user(user);
        self.jobs.forget_user(user);
        self.pending_intents.forget_user(user);
        self.notifications.lock().forget_package(package);
        self.forget_accounts_without_app();
        self.uri_grants.lock().forget_user(user);
        self.forget_icon(package);
        self.sound_permissions_changed();
        self.apps_changed();
        self.package_changed(PACKAGE_REMOVED, package, user);
        self.lifetimes.look_again();
        Ok(files.and(keys)?)
    }

    /// Opens an app as its icon would.
    pub fn open(self: &Arc<Self>, package: &str) -> Result<()> {
        let app = self.installed(package)?;
        let name = app
            .launched()
            .and_then(|activity| activity.component.item.name.clone())
            .ok_or_else(|| Error::NothingToOpen(package.to_owned()))?;
        let mut intent = Intent::new(MAIN)
            .category(LAUNCHER)
            .component(ComponentName {
                package: package.to_owned(),
                class: name,
            });
        intent.flags = NEW_TASK;
        self.begin(intent)
    }

    /// Opens an address in an app that has it for its own.
    pub fn open_address(self: &Arc<Self>, address: &str) -> Result<()> {
        let mut intent = Intent::new(VIEW).category(BROWSABLE);
        intent.data = Some(Uri(address.to_owned()));
        intent.flags = NEW_TASK;
        self.begin(intent)
    }

    pub(crate) fn begin(self: &Arc<Self>, intent: Intent) -> Result<()> {
        self.start_activity(Beginning {
            intent,
            caller: None,
            mime_type: None,
            result_to: None,
        })?;
        Ok(())
    }

    /// What an app has to ask the person for.
    pub fn permissions(&self, package: &str) -> Result<Vec<Permission>> {
        let app = self.installed(package)?;
        let asked: Vec<_> = {
            let packages = self.packages.lock();
            let requested = app.manifest.requested_permissions.iter();
            let known = requested.filter_map(|name| packages.permission(name));
            let asked = known.filter(|known| {
                let name = known.item.name.as_deref();
                is_asked_for(known) || name.is_some_and(is_special)
            });
            asked.cloned().collect()
        };
        let permissions = asked.into_iter().filter_map(|known| {
            let name = known.item.name?;
            Some(Permission {
                label: self.permission_label(&name),
                is_granted: app.is_granted(&name),
                name,
            })
        });
        Ok(permissions.collect())
    }

    pub(crate) fn permission_label(&self, name: &str) -> String {
        let device = self.device.lock().clone();
        let packages = self.packages.lock();
        let label = packages.permission(name).and_then(|known| {
            let definer = packages.get(known.item.package_name.as_deref()?)?;
            definer.text(known.item.label, &device)
        });
        let label = label.unwrap_or_else(|| name.rsplit('.').next().unwrap_or(name).to_owned());
        let mut rest = label.chars();
        match rest.next() {
            Some(first) => first.to_uppercase().chain(rest).collect(),
            None => label,
        }
    }

    /// Lets an app do something, or no longer. An app that loses something is
    /// ended, as it takes for granted what it was told.
    pub fn grant(
        self: &Arc<Self>,
        package: &str,
        permission: &str,
        is_granted: bool,
    ) -> Result<()> {
        self.packages
            .lock()
            .grant(package, permission, is_granted)?;
        if !is_granted {
            self.stop(Some(package));
        }
        self.sound_permissions_changed();
        Ok(())
    }

    /// Ends an app, or all of them.
    pub fn stop(self: &Arc<Self>, package: Option<&str>) {
        let processes: Vec<_> = {
            let mut state = self.state.lock();
            let of_app = |name: &str| package.is_none_or(|package| package == name);
            let tasks = &mut state.tasks;
            let tokens: Vec<_> = tasks
                .activities()
                .filter(|activity| of_app(activity.package()))
                .map(|activity| activity.token.clone())
                .collect();
            for token in tokens {
                tasks.remove(&token);
            }
            self.show(&mut state);
            state
                .processes
                .all()
                .filter(|(_, process)| of_app(process.package()))
                .map(|(number, _)| number)
                .collect()
        };
        processes
            .into_iter()
            .for_each(|process| self.end_process(process));
    }
}
