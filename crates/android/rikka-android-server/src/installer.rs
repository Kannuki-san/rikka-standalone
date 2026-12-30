use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::thread;

use rikka_android_binder::{
    Binder, Caller, CharSequence, Error, Exception, ParcelFile, Parcelable as _, Reader, Result,
    Writer,
};
use rikka_android_home::{Edition, GoogleServices};
use rikka_android_interfaces::android::content::pm::{
    IPackageInstaller, IPackageInstallerCallbackProxy, IPackageInstallerSession,
    IPackageInstallerSessionServer,
};
use rikka_android_session::Question;
use rikka_android_types::{
    Bitmap, Bundle, Intent, IntentSender, ParceledList, Variant, VersionedPackage,
};
use rikka_sync::Mutex;
use rikka_types::unix_millis;
use tempfile::TempDir;

use crate::System;
use crate::packages::label;

pub(crate) const INSTALLS: &str = "android.permission.REQUEST_INSTALL_PACKAGES";
const THREAD: &str = "rikka-android-installer";
const INFO_CLASS: &str = "android.content.pm.PackageInstaller$SessionInfo";
const PRESENT: i32 = 1;
const NOTHING: i32 = -1;

pub(crate) const SUCCESS: i32 = 0;
pub(crate) const FAILURE: i32 = 1;
const FAILURE_ABORTED: i32 = 3;
const FAILURE_INVALID: i32 = 4;

const SESSION_EXTRA: &str = "android.content.pm.extra.SESSION_ID";
const STATUS_EXTRA: &str = "android.content.pm.extra.STATUS";
const MESSAGE_EXTRA: &str = "android.content.pm.extra.STATUS_MESSAGE";
const PACKAGE_EXTRA: &str = "android.content.pm.extra.PACKAGE_NAME";
const APPROVAL_EXTRA: &str = "android.content.pm.extra.PRE_APPROVAL";

#[derive(Clone, Debug)]
pub(crate) struct Session {
    number: i32,
    user: u32,
    installer: String,
    package: Option<String>,
    folder: Arc<TempDir>,
    progress: f32,
    is_committed: bool,
    created: i64,
    approved: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Installations {
    sessions: Mutex<BTreeMap<i32, Session>>,
    listeners: Mutex<Vec<(i32, IPackageInstallerCallbackProxy)>>,
    pub(crate) changes: Mutex<()>,
}

impl Session {
    fn write(&self, parcel: &mut Writer) {
        const FULL_INSTALL: i32 = 1;
        const INTERNAL_ONLY: i32 = 1;
        parcel.i32(self.number);
        parcel.i32(0);
        parcel.optional_string(Some(&self.installer));
        parcel.optional_string(None);
        parcel.optional_string(None);
        parcel.f32(self.progress);
        parcel.i32(self.is_committed.into());
        parcel.i32(PRESENT);

        [FULL_INSTALL, 0, 0]
            .into_iter()
            .for_each(|word| parcel.i32(word));
        parcel.i64(NOTHING.into());
        parcel.optional_string(self.package.as_deref());
        parcel.optional_string(None);
        parcel.optional_string(None);

        parcel.i32(INTERNAL_ONLY);
        parcel.optional_string(None);
        parcel.i32(NOTHING);
        parcel.optional_string(None);
        (0..2).for_each(|_| parcel.i32(NOTHING));
        parcel.i32(0);

        parcel.i32(0);
        (0..3).for_each(|_| parcel.bool(false));
        (0..2).for_each(|_| parcel.i32(NOTHING));
        (0..3).for_each(|_| parcel.bool(false));
        parcel.i32(0);
        parcel.optional_string(None);
        parcel.bool(self.is_committed);
        parcel.bool(false);
        parcel.i32(0);
        parcel.i64(0);
        parcel.i32(0);
        parcel.i64(self.created);
        parcel.i32(0);
        parcel.i32(self.user as i32);
        parcel.i32(0);
        parcel.bool(false);
        parcel.i32(0);
        parcel.bool(false);
    }

    pub(crate) fn file(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn files(&self) -> io::Result<Vec<PathBuf>> {
        let files = fs::read_dir(self.folder.path())?;
        Ok(files.flatten().map(|file| file.path()).collect())
    }
}

impl Installations {
    fn get(&self, number: i32) -> Option<Session> {
        self.sessions.lock().get(&number).cloned()
    }

    fn own(&self, number: i32, caller: Caller) -> Result<Session> {
        let session = self
            .get(number)
            .filter(|session| session.user == caller.user);
        session.ok_or_else(|| Error::exception(Exception::Security, "no such session"))
    }

    fn change(&self, number: i32, change: impl FnOnce(&mut Session)) {
        if let Some(session) = self.sessions.lock().get_mut(&number) {
            change(session);
        }
    }

    fn commit(&self, number: i32, caller: Caller) -> Result<Session> {
        let mut sessions = self.sessions.lock();
        let session = sessions
            .get_mut(&number)
            .filter(|session| session.user == caller.user && !session.is_committed)
            .ok_or_else(|| Error::exception(Exception::Security, "no such open session"))?;
        session.is_committed = true;
        Ok(session.clone())
    }

    pub(crate) fn forget_process(&self, process: i32) {
        self.listeners.lock().retain(|(own, _)| *own != process);
    }

    fn end(&self, number: i32, is_done: bool) {
        if self.sessions.lock().remove(&number).is_none() {
            return;
        }
        self.tell(|listener| listener.on_session_finished(&number, &is_done));
    }

    fn tell(&self, tell: impl Fn(&IPackageInstallerCallbackProxy) -> Result<()>) {
        self.listeners
            .lock()
            .retain(|(_, listener)| tell(listener).is_ok());
    }
}

pub(crate) type Outcome = (i32, String);

fn report(
    system: &System,
    to: &IntentSender,
    session: Option<i32>,
    package: Option<&str>,
    outcome: Outcome,
) {
    report_with(system, to, session, package, outcome, Bundle::new());
}

fn report_with(
    system: &System,
    to: &IntentSender,
    session: Option<i32>,
    package: Option<&str>,
    (status, message): Outcome,
    extras: Bundle,
) {
    let mut extras = extras
        .with(STATUS_EXTRA, Variant::Int(status))
        .with(MESSAGE_EXTRA, Variant::Text(message));
    if let Some(session) = session {
        extras = extras.with(SESSION_EXTRA, Variant::Int(session));
    }
    if let Some(package) = package {
        extras = extras.with(PACKAGE_EXTRA, Variant::Text(package.to_owned()));
    }
    let filling = Intent {
        extras: Some(extras),
        ..Intent::default()
    };
    if let Some(target) = &to.target {
        system.send_pending(target, Some(filling));
    }
}

impl System {
    fn asks_by_itself(&self, user: u32) -> bool {
        let packages = self.packages.lock();
        packages.of_user(user).any(|app| {
            let is_store = app.name() == GoogleServices::STORE;
            app.is_system() || is_store && app.google() == Some(Edition::Google)
        })
    }

    fn label_or_name(&self, package: &str) -> String {
        self.label_of(package).unwrap_or_else(|| package.to_owned())
    }

    pub(crate) fn new_session(&self, user: u32, package: Option<String>) -> io::Result<Session> {
        let number = self.next_identity();
        Ok(Session {
            number,
            user,
            installer: self.package_of(user).unwrap_or_default(),
            package,
            folder: Arc::new(self.work_folder()?),
            progress: 0.0,
            is_committed: false,
            created: unix_millis() as i64,
            approved: None,
        })
    }

    pub(crate) fn finish_session(self: &Arc<Self>, session: &Session) -> (Option<String>, Outcome) {
        let files = session.files().map_err(crate::Error::from);
        let drafted = files.and_then(|files| {
            let draft = self.draft(&files)?;
            self.packages.lock().check(&draft.examined)?;
            Ok(draft)
        });
        let draft = match drafted {
            Ok(draft) => draft,
            Err(error) => return (None, (FAILURE_INVALID, error.to_string())),
        };
        let files = &draft.examined.files;
        let manifest = files.manifest();
        let package = manifest.package.clone();
        let before = self.packages.lock().get(&package).cloned();
        let is_own_update = before
            .as_ref()
            .is_some_and(|app| app.installer() == Some(&session.installer));
        let is_approved = session.approved.as_ref() == Some(&package);
        if !is_own_update && !is_approved && !self.asks_by_itself(session.user) {
            let device = self.device.lock().clone();
            let name = label(&manifest.application, files.resources(), &device);
            let question = Question::Install {
                app: name.unwrap_or_else(|| package.clone()),
                version: manifest.version_name.clone(),
                by: self.label_or_name(&session.installer),
                is_update: before.is_some(),
            };
            let over = self.handle_of(session.user);
            let picked = self.desk.ask(&question, over.as_deref());
            if picked.is_empty() {
                return (Some(package), (FAILURE_ABORTED, "refused".to_owned()));
            }
        }
        match self.install_draft(draft, Some(&session.installer)) {
            Ok(_) => (Some(package), (SUCCESS, "installed".to_owned())),
            Err(error) => (Some(package), (FAILURE_INVALID, error.to_string())),
        }
    }

    pub(crate) fn uninstall_for(self: &Arc<Self>, package: &str, user: u32) -> Outcome {
        let is_own = self.package_of(user).as_deref() == Some(package);
        if !self.asks_by_itself(user) || is_own {
            let question = Question::Uninstall {
                app: self.label_or_name(package),
                icon: self.icon_file(package),
            };
            let picked = self.desk.ask(&question, self.handle_of(user).as_deref());
            if picked.is_empty() {
                return (FAILURE_ABORTED, "refused".to_owned());
            }
        }
        match self.uninstall(package) {
            Ok(()) => (SUCCESS, "removed".to_owned()),
            Err(error) => (FAILURE, error.to_string()),
        }
    }
}

pub(crate) struct Installer(pub(crate) Arc<System>);

impl Installer {
    fn list(&self, is_meant: impl Fn(&Session) -> bool) -> Option<ParceledList> {
        let sessions = self.0.installations.sessions.lock();
        let meant = sessions.values().filter(|session| is_meant(session));
        Some(ParceledList::written(
            INFO_CLASS,
            meant,
            |parcel, session| {
                session.write(parcel);
            },
        ))
    }
}

impl IPackageInstaller for Installer {
    fn create_session(&self, caller: Caller, data: &mut Reader, answer: &mut Writer) -> Result<()> {
        let package = data.optional(|data| {
            (0..5).try_for_each(|_| data.i32().map(drop))?;
            data.i64()?;
            data.optional_string()
        })?;
        let session = self.0.new_session(caller.user, package.flatten())?;
        let number = session.number;
        self.0.installations.sessions.lock().insert(number, session);
        self.0
            .installations
            .tell(|listener| listener.on_session_created(&number));
        answer.i32(number);
        Ok(())
    }

    fn open_session(&self, caller: Caller, number: i32) -> Result<Option<Binder>> {
        self.0.installations.own(number, caller)?;
        let session = OpenSession {
            system: Arc::downgrade(&self.0),
            number,
        };
        Ok(Some(Binder::new(IPackageInstallerSessionServer(session))))
    }

    fn abandon_session(&self, caller: Caller, number: i32) -> Result<()> {
        self.0.installations.own(number, caller)?;
        self.0.installations.end(number, false);
        Ok(())
    }

    fn get_session_info(&self, _: Caller, data: &mut Reader, answer: &mut Writer) -> Result<()> {
        let session = self.0.installations.get(data.i32()?);
        answer.optional(session.as_ref(), |answer, session| session.write(answer));
        Ok(())
    }

    fn get_all_sessions(&self, _: Caller, _: i32) -> Result<Option<ParceledList>> {
        Ok(self.list(|_| true))
    }

    fn get_my_sessions(
        &self,
        caller: Caller,
        _: Option<String>,
        _: i32,
    ) -> Result<Option<ParceledList>> {
        Ok(self.list(|session| session.user == caller.user))
    }

    fn get_staged_sessions(&self, _: Caller) -> Result<Option<ParceledList>> {
        Ok(self.list(|_| false))
    }

    fn register_callback(&self, caller: Caller, listener: Option<Binder>, _: i32) -> Result<()> {
        let listener = listener.map(|own| (caller.process, IPackageInstallerCallbackProxy(own)));
        self.0.installations.listeners.lock().extend(listener);
        Ok(())
    }

    fn unregister_callback(&self, _: Caller, listener: Option<Binder>) -> Result<()> {
        let mut listeners = self.0.installations.listeners.lock();
        listeners.retain(|(_, known)| Some(&known.0) != listener.as_ref());
        Ok(())
    }

    fn uninstall(
        &self,
        caller: Caller,
        package: Option<VersionedPackage>,
        _: Option<String>,
        _: i32,
        report_to: Option<IntentSender>,
        _: i32,
    ) -> Result<()> {
        let Some(package) = package.and_then(|package| package.name) else {
            return Ok(());
        };
        let system = Arc::clone(&self.0);
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                let outcome = system.uninstall_for(&package, caller.user);
                if let Some(to) = report_to {
                    report(&system, &to, None, Some(&package), outcome);
                }
            })?;
        Ok(())
    }
}

struct OpenSession {
    system: Weak<System>,
    number: i32,
}

impl OpenSession {
    fn session(&self, caller: Caller) -> Result<(Arc<System>, Session)> {
        let system = self.system.upgrade().ok_or(Error::Dead)?;
        let session = system.installations.own(self.number, caller)?;
        Ok((system, session))
    }

    fn file(&self, caller: Caller, name: Option<String>) -> Result<PathBuf> {
        let (_, session) = self.session(caller)?;
        let name = name.unwrap_or_default();
        let is_plain = Path::new(&name).file_name() == Some(name.as_ref());
        match is_plain && !session.is_committed {
            true => Ok(session.file(&name)),
            false => Err(Error::exception(Exception::IllegalArgument, "no such file")),
        }
    }
}

impl IPackageInstallerSession for OpenSession {
    fn set_client_progress(&self, caller: Caller, progress: f32) -> Result<()> {
        let (system, _) = self.session(caller)?;
        let number = self.number;
        system
            .installations
            .change(number, |session| session.progress = progress);
        system
            .installations
            .tell(|listener| listener.on_session_progress_changed(&number, &progress));
        Ok(())
    }

    fn get_names(&self, caller: Caller) -> Result<Vec<String>> {
        let (_, session) = self.session(caller)?;
        let files = session.files()?.into_iter();
        let names = files.filter_map(|file| Some(file.file_name()?.to_str()?.to_owned()));
        Ok(names.collect())
    }

    fn open_write(
        &self,
        caller: Caller,
        name: Option<String>,
        offset: i64,
        _: i64,
    ) -> Result<Option<ParcelFile>> {
        let path = self.file(caller, name)?;
        let mut file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(offset.max(0) as u64))?;
        Ok(Some(ParcelFile(OwnedFd::from(file))))
    }

    fn open_read(&self, caller: Caller, name: Option<String>) -> Result<Option<ParcelFile>> {
        let file = File::open(self.file(caller, name)?)?;
        Ok(Some(ParcelFile(OwnedFd::from(file))))
    }

    fn close(&self, _: Caller) -> Result<()> {
        Ok(())
    }

    fn commit(&self, caller: Caller, report_to: Option<IntentSender>, _: bool) -> Result<()> {
        let system = self.system.upgrade().ok_or(Error::Dead)?;
        let session = system.installations.commit(self.number, caller)?;
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                let (package, outcome) = system.finish_session(&session);
                let is_done = outcome.0 == SUCCESS;
                if let Some(to) = report_to {
                    let number = Some(session.number);
                    report(&system, &to, number, package.as_deref(), outcome);
                }
                system.installations.end(session.number, is_done);
            })?;
        Ok(())
    }

    fn request_user_preapproval(
        &self,
        caller: Caller,
        data: &mut Reader,
        _: &mut Writer,
    ) -> Result<()> {
        let details = data.optional(|data| {
            if data.i32()? != 0 {
                Bitmap::read(data)?;
            }
            let label = CharSequence::read(data)?.0.unwrap_or_default();
            let _locale = data.string8()?;
            let package = data.string8()?.unwrap_or_default();
            Ok((label, package))
        })?;
        let report_to = data.optional(IntentSender::read)?;
        let (Some((label, package)), Some(to)) = (details, report_to) else {
            return Ok(());
        };
        let (system, session) = self.session(caller)?;
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                let is_update = system.packages.lock().get(&package).is_some();
                let question = Question::Install {
                    app: label,
                    version: None,
                    by: system.label_or_name(&session.installer),
                    is_update,
                };
                let over = system.handle_of(session.user);
                let is_approved = system.asks_by_itself(session.user)
                    || !system.desk.ask(&question, over.as_deref()).is_empty();
                let outcome = match is_approved {
                    true => (SUCCESS, "approved".to_owned()),
                    false => (FAILURE_ABORTED, "refused".to_owned()),
                };
                if is_approved {
                    system.installations.change(session.number, |session| {
                        session.approved = Some(package.clone());
                    });
                } else {
                    system.installations.end(session.number, false);
                }
                let extras = Bundle::new().with(APPROVAL_EXTRA, Variant::Bool(true));
                let number = Some(session.number);
                report_with(&system, &to, number, Some(&package), outcome, extras);
            })?;
        Ok(())
    }

    fn abandon(&self, caller: Caller) -> Result<()> {
        let (system, session) = self.session(caller)?;
        system.installations.end(session.number, false);
        Ok(())
    }

    fn get_parent_session_id(&self, _: Caller) -> Result<i32> {
        Ok(NOTHING)
    }
}
