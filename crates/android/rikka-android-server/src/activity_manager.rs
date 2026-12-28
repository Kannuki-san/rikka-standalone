use std::os::fd::AsFd as _;
use std::sync::Arc;
use std::time::Duration;

use rikka_android_binder::{
    Binder, Caller, Exception, Reader, Result, Value as _, Writer,
};
use rikka_android_interfaces::android::app::{
    IActivityManager, IApplicationThreadProxy, IServiceConnectionProxy,
};
use rikka_android_interfaces::android::content::{
    IIntentReceiverProxy, IIntentSender, IIntentSenderServer,
};
use rikka_android_types::{
    ApplicationInfo, Bundle, CameraCompatibilityInfo, CompatibilityInfo, ComponentName, Configuration,
    ContentProviderHolder, Intent, IntentFilter, ProviderInfo, ProviderInfoList, ServiceInfo,
    Variant,
};
use rikka_sync::Condvar;

use crate::activities::{Stage, Token};
use crate::activity_task_manager::{Beginning, into_exception};
use crate::matching::quality;
use crate::processes::Process;
use crate::system::State;
use crate::{Error, Start, System, settings};

const PROGRAM: &str = "/system/bin/app_process64";
const MAIN_CLASS: &str = "android.app.ActivityThread";
const NETWORK_GROUP: u32 = 3003;
const EVERYBODY: u32 = 9997;
const CACHE_OFFSET: u32 = 10_000;
const SHARED_OFFSET: u32 = 40_000;
const FIRST_USER_APP: u32 = 10_000;
const TOP: i32 = 2;
const BOUND: i32 = 5;
const GRANTED: i32 = 0;
const DENIED: i32 = -1;
const ANY_USER_GRANT: u32 = 1000;
const PROVIDER_WAIT: Duration = Duration::from_secs(20);
const SECONDS_24: &str = "24";

pub(crate) const CREATES: i64 = 1;
const EXPORTED_RECEIVER: i32 = 2;
const PENDING_BROADCAST: i32 = 1;
const PENDING_ACTIVITY: i32 = 2;
const PENDING_SERVICE: i32 = 4;
const PENDING_FOREGROUND_SERVICE: i32 = 5;
const NO_CREATE: i32 = 1 << 29;
const CANCELS_CURRENT: i32 = 1 << 28;
const UPDATES_CURRENT: i32 = 1 << 27;
const IS_ONE_SHOT: i32 = 1 << 30;
const IS_IMMUTABLE: i32 = 1 << 26;

/// Somebody who hears of what happens on the device.
#[derive(Clone, Debug)]
pub(crate) struct Receiver {
    process: i32,
    user: u32,
    callback: Binder,
    filter: IntentFilter,
    permission: Option<String>,
    is_exported: bool,
}

/// A service that runs in a process.
#[derive(Clone, Debug)]
pub(crate) struct Running {
    pub(crate) token: Binder,
    name: ComponentName,
    info: ServiceInfo,
    process: i32,
    is_made: bool,
    is_started: bool,
    last_start: i32,
    /// Intents that wait until the service is made.
    starts: Vec<Intent>,
    /// What it answered to those who bound it, by the intent they used.
    binds: Vec<Bind>,
}

#[derive(Clone, Debug)]
struct Bind {
    token: Binder,
    intent: Intent,
    answer: Option<Option<Binder>>,
}

/// Somebody who uses a service.
#[derive(Clone, Debug)]
pub(crate) struct Binding {
    service: Binder,
    bind: Binder,
    connection: Binder,
    process: i32,
}

/// An app that waits for a provider to be made.
#[derive(Debug)]
pub(crate) struct ProviderWait {
    authority: String,
    changed: Arc<Condvar>,
}

fn same_intent(one: &Intent, other: &Intent) -> bool {
    one.action == other.action
        && one.data == other.data
        && one.mime_type == other.mime_type
        && one.package == other.package
        && one.component == other.component
        && one.identifier == other.identifier
        && one.categories == other.categories
}

fn full_name(info: &rikka_android_types::ComponentInfo) -> ComponentName {
    ComponentName {
        package: info.item.package_name.clone().unwrap_or_default(),
        class: info.item.name.clone().unwrap_or_default(),
    }
}

impl System {
    /// Starts a process for a part of an app. It tells when it is ready.
    pub(crate) fn start_process(
        &self,
        state: &mut State,
        name: &str,
        application: &ApplicationInfo,
    ) -> Result<i32, Error> {
        let user = application.uid as u32;
        let package = application.item.package_name.clone().unwrap_or_default();
        let own = user.saturating_sub(FIRST_USER_APP);
        let start = Start {
            user,
            groups: vec![
                NETWORK_GROUP,
                EVERYBODY,
                FIRST_USER_APP + CACHE_OFFSET + own,
                FIRST_USER_APP + SHARED_OFFSET + own,
            ],
            program: PROGRAM.to_owned(),
            arguments: vec![
                "/system/bin".to_owned(),
                "--application".to_owned(),
                format!("--nice-name={name}"),
                MAIN_CLASS.to_owned(),
                format!("seq={}", self.next_identity()),
            ],
        };
        let number = self.keeper.start(start)?;
        tracing::info!(name, number, user, "started process");
        state.processes.add(
            number,
            Process {
                name: name.to_owned(),
                package,
                user,
                thread: None,
                providers: Default::default(),
            },
        );
        Ok(number)
    }

    /// Gives a new process its app, and what waits for it.
    fn attach(self: &Arc<Self>, caller: Caller, thread: Binder) -> Result<()> {
        let thread = IApplicationThreadProxy(thread);
        let mut state = self.state.lock();
        let Some(process) = state.processes.get_mut(caller.process) else {
            return Err(rikka_android_binder::Error::exception(
                Exception::Security,
                "process was not started for an app",
            ));
        };
        process.thread = Some(thread.clone());
        let process = process.clone();
        let app = self.packages.lock().get(&process.package).cloned();
        let Some(app) = app else {
            return Err(rikka_android_binder::Error::Dead);
        };
        let providers = app.manifest.providers.iter().filter(|provider| {
            let component = &provider.info.component;
            component.is_enabled
                && component.process_name.as_deref() == Some(&process.name)
        });
        let providers: Vec<_> = providers.map(|provider| app.provider(&provider.info)).collect();
        self.bind_application(&thread, &process.name, &app.application, providers)?;
        let activities: Vec<_> = state
            .tasks
            .activities()
            .filter(|activity| {
                activity.process == caller.process && activity.stage == Stage::Waiting
            })
            .map(|activity| activity.token.clone())
            .collect();
        for token in activities {
            self.launch_in(&mut state, &token, &thread);
        }
        let services: Vec<_> = state
            .running
            .iter()
            .filter(|service| service.process == caller.process && !service.is_made)
            .map(|service| service.token.clone())
            .collect();
        for token in services {
            make_service(&mut state, &token, &thread);
        }
        Ok(())
    }

    fn bind_application(
        &self,
        thread: &IApplicationThreadProxy,
        process: &str,
        application: &ApplicationInfo,
        providers: Vec<ProviderInfo>,
    ) -> Result<()> {
        let device = self.device.lock().clone();
        let configuration = device.configuration(device.width, device.height);
        let core = Bundle::new()
            .with("time_12_24", Variant::Text(SECONDS_24.to_owned()))
            .with("debug_view_attributes", Variant::Int(0));
        let settings = Bundle::new().with("0", Variant::Bundle(core));
        let nothing = |parcel: &mut Writer| parcel.i32(0);
        let result = thread.bind_application(|parcel| {
            parcel.string(process);
            Some(application.clone()).write(parcel);
            parcel.optional_string(None);
            parcel.optional_string(None);
            parcel.bool(false);
            Some(ProviderInfoList {
                providers: providers.into_iter().map(Some).collect(),
            })
            .write(parcel);
            nothing(parcel);
            nothing(parcel);
            nothing(parcel);
            parcel.binder(None);
            parcel.binder(None);
            parcel.i32(0);
            (0..4).for_each(|_| parcel.bool(false));
            Some(configuration).write(parcel);
            Some(compatibility()).write(parcel);
            parcel.i32(0);
            Some(settings).write(parcel);
            parcel.string("unknown");
            nothing(parcel);
            nothing(parcel);
            (0..3).for_each(|_| parcel.i32(0));
            parcel.bool(false);
            nothing(parcel);
            parcel.file(self.shared_memory.as_fd());
            parcel.i64(0);
            parcel.i64(0);
        });
        result.map(|_| ())
    }

    /// Forgets a process with everything that ran in it.
    pub(crate) fn forget_process(self: &Arc<Self>, number: i32) {
        self.forget_writing(number);
        self.copied.lock().forget_process(number);
        self.alarms.forget_process(number);
        self.focus.forget_process(number);
        self.connectivity.lock().forget_process(number);
        let mut state = self.state.lock();
        let Some(process) = state.processes.remove(number) else {
            return;
        };
        tracing::info!(name = process.name, number, "process ended");
        state.device_listeners.remove(&number);
        let gone: Vec<_> = state
            .tasks
            .activities()
            .filter(|activity| activity.process == number)
            .map(|activity| activity.token.clone())
            .collect();
        for token in gone {
            state.tasks.remove(&token);
        }
        let layers: Vec<_> = state
            .windows
            .iter()
            .filter(|window| window.process == number)
            .map(|window| window.layer)
            .collect();
        layers.into_iter().for_each(|layer| state.surfaces.remove(layer));
        state.windows.retain(|window| window.process != number);
        state.display_listeners.remove(&number);
        state.receivers.retain(|receiver| receiver.process != number);
        state.bindings.retain(|binding| binding.process != number);
        let dead: Vec<_> = state
            .running
            .iter()
            .filter(|service| service.process == number)
            .cloned()
            .collect();
        state.running.retain(|service| service.process != number);
        for service in dead {
            let users = state.bindings.iter().filter(|binding| binding.service == service.token);
            for binding in users {
                let connection = IServiceConnectionProxy(binding.connection.clone());
                let _ = connection.connected(&Some(service.name.clone()), &None, &None, &true);
            }
            state.bindings.retain(|binding| binding.service != service.token);
        }
    }

    pub(crate) fn is_permitted(&self, permission: &str, user: u32) -> bool {
        if user <= ANY_USER_GRANT {
            return true;
        }
        let packages = self.packages.lock();
        packages.of_user(user).any(|app| app.is_granted(permission))
    }

    /// Finds the service an intent means, and lets it run.
    fn run_service(
        self: &Arc<Self>,
        state: &mut State,
        caller: Caller,
        intent: &Intent,
        mime_type: Option<&str>,
    ) -> Result<Option<Binder>, Error> {
        let Some(info) = self.resolve_service(intent, mime_type) else {
            tracing::info!(?intent.action, ?intent.component, "no service answers intent");
            return Ok(None);
        };
        let application = info.component.application.clone();
        let user = application.uid as u32;
        let is_own = caller.user == user || caller.user <= ANY_USER_GRANT;
        let is_allowed = is_own
            || info.component.is_exported
                && info
                    .permission
                    .as_deref()
                    .is_none_or(|permission| self.is_permitted(permission, caller.user));
        if !is_allowed {
            return Err(rikka_android_binder::Error::exception(
                Exception::Security,
                "service is not open to other apps",
            )
            .into());
        }
        let name = full_name(&info.component);
        if let Some(running) = state.running.iter().find(|running| running.name == name) {
            return Ok(Some(running.token.clone()));
        }
        let process_name = info.component.process_name.clone().unwrap_or_default();
        let process = match state.processes.find(&process_name, user) {
            Some((number, _)) => number,
            None => self.start_process(state, &process_name, &application)?,
        };
        let token = Binder::new(Token("android.app.IServiceToken"));
        state.running.push(Running {
            token: token.clone(),
            name,
            info,
            process,
            is_made: false,
            is_started: false,
            last_start: 0,
            starts: Vec::new(),
            binds: Vec::new(),
        });
        let thread = state.processes.get(process).and_then(|process| process.thread.clone());
        if let Some(thread) = thread {
            make_service(state, &token, &thread);
        }
        Ok(Some(token))
    }

    fn start_service(
        self: &Arc<Self>,
        caller: Caller,
        intent: Intent,
        mime_type: Option<&str>,
    ) -> Result<Option<ComponentName>, Error> {
        let mut state = self.state.lock();
        let Some(token) = self.run_service(&mut state, caller, &intent, mime_type)? else {
            return Ok(None);
        };
        let Some(running) = state.running.iter_mut().find(|running| running.token == token) else {
            return Ok(None);
        };
        running.is_started = true;
        running.starts.push(intent);
        let name = running.name.clone();
        if running.is_made {
            deliver_starts(&mut state, &token);
        }
        Ok(Some(name))
    }

    /// Ends a service nobody needs any more.
    fn stop_if_unused(&self, state: &mut State, token: &Binder) {
        let is_used = state.bindings.iter().any(|binding| binding.service == *token);
        let Some(at) = state.running.iter().position(|running| running.token == *token) else {
            return;
        };
        if is_used || state.running[at].is_started {
            return;
        }
        let running = state.running.remove(at);
        let process = state.processes.get(running.process);
        if let Some(thread) = process.and_then(|process| process.thread.as_ref()) {
            for bind in &running.binds {
                let _ = thread.schedule_unbind_service(
                    &Some(running.token.clone()),
                    &Some(bind.token.clone()),
                    &Some(bind.intent.clone()),
                );
            }
            let _ = thread.schedule_stop_service(&Some(running.token.clone()));
        }
    }

    /// Tells an intent to everybody who listens for it.
    pub(crate) fn broadcast(
        self: &Arc<Self>,
        caller: Caller,
        intent: &Intent,
        mime_type: Option<&str>,
        extras: Option<&Bundle>,
    ) {
        let state = self.state.lock();
        for receiver in &state.receivers {
            let is_own = receiver.user == caller.user;
            let is_allowed = is_own
                || caller.user <= ANY_USER_GRANT
                || receiver.is_exported
                    && receiver
                        .permission
                        .as_deref()
                        .is_none_or(|permission| self.is_permitted(permission, caller.user));
            if !is_allowed || quality(&receiver.filter, intent, mime_type, false).is_none() {
                continue;
            }
            if let Some(package) = &intent.package {
                let process = state.processes.get(receiver.process);
                if process.is_none_or(|process| process.package != *package) {
                    continue;
                }
            }
            let callback = IIntentReceiverProxy(receiver.callback.clone());
            let told = callback.perform_receive(
                &Some(intent.clone()),
                &0,
                &None,
                &extras.cloned(),
                &false,
                &false,
                &0,
            );
            if let Err(error) = told {
                tracing::debug!(%error, "failed to deliver broadcast");
            }
        }
        drop(state);
        self.broadcast_to_manifests(caller, intent, mime_type);
    }

    fn broadcast_to_manifests(
        self: &Arc<Self>,
        caller: Caller,
        intent: &Intent,
        mime_type: Option<&str>,
    ) {
        for info in self.query_receivers(intent, mime_type) {
            let user = info.component.application.uid as u32;
            let is_explicit = intent.component.is_some() || intent.package.is_some();
            if !is_explicit || caller.user != user && !info.component.is_exported {
                continue;
            }
            let state = self.state.lock();
            let process = info.component.process_name.as_deref().unwrap_or_default();
            let Some((_, process)) = state.processes.find(process, user) else {
                continue;
            };
            let Some(thread) = &process.thread else {
                continue;
            };
            let mut intent = intent.clone();
            intent.component = Some(full_name(&info.component));
            let told = thread.schedule_receiver(
                &Some(intent),
                &Some(info),
                &Some(compatibility()),
                &0,
                &None,
                &None,
                &false,
                &false,
                &0,
                &TOP,
                &(caller.user as i32),
                &None,
            );
            if let Err(error) = told {
                tracing::debug!(%error, "failed to deliver broadcast");
            }
        }
    }

    fn provider_holder(
        self: &Arc<Self>,
        caller: Caller,
        authority: &str,
    ) -> Result<Option<ContentProviderHolder>, Error> {
        if authority == settings::AUTHORITY {
            let info = ProviderInfo {
                authority: Some(authority.to_owned()),
                ..self.provider_of_android()
            };
            return Ok(Some(holder(info, Binder::new(settings::SettingsProvider(Arc::clone(self))))));
        }
        let Some((_, info)) = self.packages.lock().provider(authority) else {
            tracing::debug!(authority, "nobody provides authority");
            return Ok(None);
        };
        let user = info.component.application.uid as u32;
        if user != caller.user && !info.component.is_exported && !info.grants_uri_permissions {
            return Err(rikka_android_binder::Error::exception(
                Exception::Security,
                format!("provider {authority} is not open to other apps"),
            )
            .into());
        }
        let name = info.component.process_name.clone().unwrap_or_default();
        let mut state = self.state.lock();
        let process = match state.processes.find(&name, user) {
            Some((number, _)) => number,
            None => self.start_process(&mut state, &name, &info.component.application)?,
        };
        if process == caller.process {
            return Ok(Some(ContentProviderHolder {
                is_local: true,
                ..holder_without_provider(info)
            }));
        }
        let changed = Arc::new(Condvar::new());
        state.provider_waits.push(ProviderWait {
            authority: authority.to_owned(),
            changed: Arc::clone(&changed),
        });
        loop {
            let known = state.processes.get(process);
            let Some(known) = known else {
                return Ok(None);
            };
            if let Some(provider) = known.providers.get(authority) {
                return Ok(Some(holder(info, provider.clone())));
            }
            let (next, is_late) = changed.wait_timeout(state, PROVIDER_WAIT);
            state = next;
            if is_late.timed_out() {
                tracing::warn!(authority, "provider was not made in time");
                return Ok(None);
            }
        }
    }

    fn provider_of_android(&self) -> ProviderInfo {
        let packages = self.packages.lock();
        let mut info = ProviderInfo::default();
        if let Some(android) = packages.get(crate::packages::ANDROID) {
            info.component.application = android.application.clone();
        }
        info.component.item.package_name = Some("com.android.providers.settings".to_owned());
        info.component.item.name =
            Some("com.android.providers.settings.SettingsProvider".to_owned());
        info.component.is_enabled = true;
        info.component.is_exported = true;
        info
    }
}

fn holder_without_provider(info: ProviderInfo) -> ContentProviderHolder {
    ContentProviderHolder {
        info,
        connection: Some(Binder::new(Token("android.app.IProviderConnection"))),
        needs_no_release: true,
        ..ContentProviderHolder::default()
    }
}

fn holder(info: ProviderInfo, provider: Binder) -> ContentProviderHolder {
    ContentProviderHolder {
        provider: Some(provider),
        ..holder_without_provider(info)
    }
}

pub(crate) fn compatibility() -> CompatibilityInfo {
    const NEVER_NEEDS: i32 = 4;
    const UNDEFINED: i32 = -1;
    CompatibilityInfo {
        flags: NEVER_NEEDS,
        scale: 1.0,
        inverted_scale: 1.0,
        density_scale: 1.0,
        inverted_density_scale: 1.0,
        camera: Some(CameraCompatibilityInfo {
            rotate_and_crop: UNDEFINED,
            display_rotation: UNDEFINED,
            ..CameraCompatibilityInfo::default()
        }),
        ..CompatibilityInfo::default()
    }
}

fn make_service(state: &mut State, token: &Binder, thread: &IApplicationThreadProxy) {
    let Some(running) = state.running.iter_mut().find(|running| running.token == *token) else {
        return;
    };
    running.is_made = true;
    let made = thread.schedule_create_service(
        &Some(token.clone()),
        &Some(running.info.clone()),
        &Some(compatibility()),
        &BOUND,
    );
    if let Err(error) = made {
        tracing::warn!(%error, "failed to make service");
        return;
    }
    for bind in running.binds.clone() {
        ask_for_binding(thread, token, &bind);
    }
    deliver_starts(state, token);
}

fn ask_for_binding(thread: &IApplicationThreadProxy, service: &Binder, bind: &Bind) {
    let asked = thread.schedule_bind_service(
        &Some(service.clone()),
        &Some(bind.token.clone()),
        &Some(bind.intent.clone()),
        &false,
        &BOUND,
        &0,
    );
    if let Err(error) = asked {
        tracing::warn!(%error, "failed to bind service");
    }
}

fn deliver_starts(state: &mut State, token: &Binder) {
    const ARGUMENTS: &str = "android.app.ServiceStartArgs";
    let Some(running) = state.running.iter_mut().find(|running| running.token == *token) else {
        return;
    };
    let starts = std::mem::take(&mut running.starts);
    if starts.is_empty() {
        return;
    }
    let first = running.last_start + 1;
    running.last_start += starts.len() as i32;
    let process = running.process;
    let thread = state.processes.get(process).and_then(|process| process.thread.as_ref());
    let Some(thread) = thread else {
        return;
    };
    let told = thread.schedule_service_args(&Some(token.clone()), &Some(
        rikka_android_types::ParceledList::new(
            ARGUMENTS,
            &starts
                .into_iter()
                .zip(first..)
                .map(|(intent, number)| rikka_android_types::ServiceStart {
                    is_task_removed: false,
                    number,
                    flags: 0,
                    intent: Some(intent),
                })
                .collect::<Vec<_>>(),
        ),
    ));
    if let Err(error) = told {
        tracing::warn!(%error, "failed to start service");
    }
}

/// An intent an app has given others to send in its name.
struct Pending {
    system: Arc<System>,
    kind: i32,
    package: String,
    user: u32,
    intents: Vec<Intent>,
    mime_types: Vec<String>,
    flags: i32,
    request: i32,
    result_to: Option<(Binder, Option<String>)>,
    is_canceled: std::sync::atomic::AtomicBool,
}

impl Pending {
    fn fire(&self, code: i32, filling: Option<Intent>, finished: Option<Binder>) -> i32 {
        use std::sync::atomic::Ordering;
        const CANCELED: i32 = -96;
        let was_canceled = match self.flags & IS_ONE_SHOT {
            0 => self.is_canceled.load(Ordering::Relaxed),
            _ => self.is_canceled.swap(true, Ordering::Relaxed),
        };
        if was_canceled {
            return CANCELED;
        }
        let caller = Caller {
            process: 0,
            user: self.user,
        };
        let mut intents = self.intents.clone();
        if let (Some(last), Some(filling)) = (intents.last_mut(), filling)
            && self.flags & IS_IMMUTABLE == 0
        {
            fill_in(last, filling);
        }
        for (index, intent) in intents.iter().enumerate() {
            let mime_type = self.mime_types.get(index).cloned();
            match self.kind {
                PENDING_ACTIVITY => {
                    let mut intent = intent.clone();
                    if self.result_to.is_none() {
                        intent.flags |= 0x1000_0000;
                    }
                    let started = self.system.start_activity(Beginning {
                        intent,
                        mime_type,
                        caller: Some(caller),
                        result_to: self.result_to.clone().map(|(activity, who)| {
                            crate::activities::ResultTo {
                                activity,
                                who,
                                request: self.request,
                            }
                        }),
                    });
                    if let Err(error) = started {
                        tracing::warn!(%error, "failed to start pending activity");
                    }
                }
                PENDING_BROADCAST => {
                    self.system.broadcast(caller, intent, mime_type.as_deref(), None);
                }
                PENDING_SERVICE | PENDING_FOREGROUND_SERVICE => {
                    let started =
                        self.system.start_service(caller, intent.clone(), mime_type.as_deref());
                    if let Err(error) = started {
                        tracing::warn!(%error, "failed to start pending service");
                    }
                }
                kind => tracing::warn!(kind, "unknown kind of pending intent"),
            }
        }
        if let Some(finished) = finished {
            let _ = IIntentReceiverProxy(finished).perform_receive(
                &intents.last().cloned(),
                &code,
                &None,
                &None,
                &false,
                &false,
                &0,
            );
        }
        0
    }
}

fn fill_in(intent: &mut Intent, filling: Intent) {
    intent.action = intent.action.take().or(filling.action);
    if intent.data.is_none() && intent.mime_type.is_none() {
        intent.data = filling.data;
        intent.mime_type = filling.mime_type;
    }
    if intent.categories.is_empty() {
        intent.categories = filling.categories;
    }
    intent.package = intent.package.take().or(filling.package);
    intent.clip = intent.clip.take().or(filling.clip);
    intent.flags |= filling.flags;
    let added = filling.extras.and_then(|extras| extras.values().ok()).unwrap_or_default();
    for (name, value) in added {
        let extras = intent.extras.take().unwrap_or_default();
        intent.extras = Some(extras.with(name, value));
    }
}

struct Sender(Arc<Pending>);

impl IIntentSender for Sender {
    fn send(
        &self,
        _: Caller,
        code: i32,
        intent: Option<Intent>,
        _: Option<String>,
        _: Option<Binder>,
        finished: Option<Binder>,
        _: Option<String>,
        _: Option<Bundle>,
    ) -> Result<()> {
        self.0.fire(code, intent, finished);
        Ok(())
    }
}

/// The pending intents apps have asked for, which are the same for the same
/// question.
#[derive(Default)]
pub(crate) struct PendingIntents(rikka_sync::Mutex<Vec<(Binder, Arc<Pending>)>>);

impl std::fmt::Debug for PendingIntents {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("PendingIntents").finish_non_exhaustive()
    }
}

impl PendingIntents {
    fn find(&self, sender: &Binder) -> Option<Arc<Pending>> {
        let known = self.0.lock();
        let found = known.iter().find(|(known, _)| known == sender);
        found.map(|(_, pending)| Arc::clone(pending))
    }

    fn get(&self, pending: Pending) -> Option<Binder> {
        use std::sync::atomic::Ordering;
        let mut known = self.0.lock();
        let at = known.iter().position(|(_, other)| {
            other.kind == pending.kind
                && other.package == pending.package
                && other.request == pending.request
                && !other.is_canceled.load(Ordering::Relaxed)
                && other.intents.len() == pending.intents.len()
                && other.intents.iter().zip(&pending.intents).all(|(one, other)| same_intent(one, other))
        });
        if let Some(at) = at {
            if pending.flags & (CANCELS_CURRENT | UPDATES_CURRENT) == 0 {
                return Some(known[at].0.clone());
            }
            if pending.flags & CANCELS_CURRENT != 0 {
                known[at].1.is_canceled.store(true, Ordering::Relaxed);
            }
            known.remove(at);
        }
        if pending.flags & NO_CREATE != 0 {
            return None;
        }
        let pending = Arc::new(pending);
        let sender = Binder::new(IIntentSenderServer(Sender(Arc::clone(&pending))));
        known.push((sender.clone(), pending));
        Some(sender)
    }
}

impl System {
    /// Lets somebody hear of a service, which is started for that if `flags` say
    /// so. Tells whether there is one.
    pub(crate) fn bind_to_service(
        self: &Arc<Self>,
        caller: Caller,
        intent: Intent,
        mime_type: Option<String>,
        connection: Binder,
        flags: i64,
    ) -> Result<bool> {
        let mut state = self
            .state.lock();
        let is_running = self
            .resolve_service(&intent, mime_type.as_deref())
            .is_some_and(|info| {
                let name = full_name(&info.component);
                state.running.iter().any(|running| running.name == name)
            });
        if !is_running && flags & CREATES == 0 {
            return Ok(false);
        }
        let found = self
            .run_service(&mut state, caller, &intent, mime_type.as_deref())
            .map_err(into_exception)?;
        let Some(service) = found else {
            return Ok(false);
        };
        let running = state.running.iter_mut().find(|running| running.token == service);
        let Some(running) = running else {
            return Ok(false);
        };
        let process = running.process;
        let known = running.binds.iter().find(|bind| same_intent(&bind.intent, &intent)).cloned();
        let is_new = known.is_none();
        let bind = known.unwrap_or_else(|| Bind {
            token: Binder::new(Token("android.app.IBindToken")),
            intent,
            answer: None,
        });
        let name = running.name.clone();
        let is_made = running.is_made;
        if is_new {
            running.binds.push(bind.clone());
        }
        state.bindings.push(Binding {
            service: service.clone(),
            bind: bind.token.clone(),
            connection: connection.clone(),
            process: caller.process,
        });
        if let Some(answer) = bind.answer {
            IServiceConnectionProxy(connection).connected(&Some(name), &answer, &None, &false)?;
        } else if is_new && is_made {
            let thread = state.processes.get(process).and_then(|process| process.thread.as_ref());
            if let Some(thread) = thread {
                ask_for_binding(thread, &service, &bind);
            }
        }
        Ok(true)
    }

    /// Forgets who heard of services over a connection.
    pub(crate) fn unbind_from_service(self: &Arc<Self>, connection: &Binder) -> bool {
        let mut state = self.state.lock();
        let of_connection = |binding: &Binding| binding.connection == *connection;
        let services: Vec<_> = state
            .bindings
            .iter()
            .filter(|binding| of_connection(binding))
            .map(|binding| binding.service.clone())
            .collect();
        state.bindings.retain(|binding| !of_connection(binding));
        for service in &services {
            self.stop_if_unused(&mut state, service);
        }
        !services.is_empty()
    }

    /// The name a person knows an app by.
    pub(crate) fn label_of(&self, package: &str) -> Option<String> {
        let device = self.device.lock().clone();
        self.packages.lock().get(package)?.label(&device)
    }

    /// The package of an app by its user.
    pub(crate) fn package_of(&self, user: u32) -> Option<String> {
        let packages = self.packages.lock();
        packages.all().find(|app| app.user() == user).map(|app| app.name().to_owned())
    }

    /// Sends what an app has prepared, on behalf of the person.
    pub(crate) fn send_pending(&self, sender: &Binder, filling: Option<Intent>) {
        if let Some(pending) = self.pending_intents.find(sender) {
            pending.fire(0, filling, None);
        }
    }
}

pub(crate) struct ActivityManager(pub(crate) Arc<System>);

impl IActivityManager for ActivityManager {
    fn attach_application(&self, caller: Caller, thread: Option<Binder>, _: i64) -> Result<()> {
        self.0.attach(caller, thread.ok_or(rikka_android_binder::Error::Parcel)?)
    }

    fn finish_attach_application(&self, _: Caller, _: i64, _: i64) -> Result<()> {
        Ok(())
    }

    fn check_permission(&self, _: Caller, permission: Option<String>, _: i32, user: i32) -> Result<i32> {
        let is_permitted =
            permission.is_none_or(|permission| self.0.is_permitted(&permission, user as u32));
        Ok(if is_permitted { GRANTED } else { DENIED })
    }

    fn check_permission_for_device(
        &self,
        caller: Caller,
        permission: Option<String>,
        process: i32,
        user: i32,
        _: i32,
    ) -> Result<i32> {
        self.check_permission(caller, permission, process, user)
    }

    fn get_current_user_id(&self, _: Caller) -> Result<i32> {
        Ok(0)
    }

    fn is_user_running(&self, _: Caller, user: i32, _: i32) -> Result<bool> {
        Ok(user == 0)
    }

    fn is_user_a_monkey(&self, _: Caller) -> Result<bool> {
        Ok(false)
    }

    fn get_process_limit(&self, _: Caller) -> Result<i32> {
        Ok(-1)
    }

    fn get_configuration(&self, _: Caller) -> Result<Option<Configuration>> {
        let device = self.0.device.lock();
        Ok(Some(device.configuration(device.width, device.height)))
    }

    fn register_uid_observer(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: i32,
        _: i32,
        _: Option<String>,
    ) -> Result<()> {
        Ok(())
    }

    fn register_process_observer(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn set_process_important(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: i32,
        _: bool,
        _: Option<String>,
    ) -> Result<()> {
        Ok(())
    }

    fn get_memory_info(&self, _: Caller, _: &mut Reader, answer: &mut Writer) -> Result<()> {
        const THRESHOLD: i64 = 256 << 20;
        let info = rustix::system::sysinfo();
        let unit = i64::from(info.mem_unit);
        let total = info.totalram as i64 * unit;
        let available = (info.freeram + info.bufferram) as i64 * unit;
        answer.i32(1);
        [total, available, available, total, THRESHOLD]
            .into_iter()
            .for_each(|bytes| answer.i64(bytes));
        answer.bool(false);
        (0..4).for_each(|_| answer.i64(THRESHOLD));
        Ok(())
    }

    fn handle_application_crash(&self, caller: Caller, data: &mut Reader, _: &mut Writer) -> Result<()> {
        let _app = data.binder()?;
        let has_info = data.bool()?;
        let mut parts = Vec::new();
        for _ in 0..5 {
            if has_info {
                parts.push(data.optional_string().ok().flatten().unwrap_or_default());
                if parts.len() == 5 {
                    let _line = data.i32();
                    parts.push(data.optional_string().ok().flatten().unwrap_or_default());
                }
            }
        }
        tracing::error!(process = caller.process, "app crashed: {}", parts.join(" "));
        self.0.keeper.kill(caller.process)?;
        Ok(())
    }

    fn handle_application_wtf(&self, caller: Caller, data: &mut Reader, answer: &mut Writer) -> Result<()> {
        let _app = data.binder()?;
        let tag = data.optional_string()?;
        tracing::warn!(process = caller.process, ?tag, "app met what should never happen");
        answer.bool(false);
        Ok(())
    }

    fn register_receiver_with_feature(
        &self,
        caller: Caller,
        _: Option<Binder>,
        _: Option<String>,
        _: Option<String>,
        _: Option<String>,
        callback: Option<Binder>,
        filter: Option<IntentFilter>,
        permission: Option<String>,
        _: i32,
        flags: i32,
    ) -> Result<Option<Intent>> {
        let Some(filter) = filter else {
            return Ok(None);
        };
        let sticky = filter
            .actions
            .iter()
            .flatten()
            .find_map(|action| self.0.sticky_intent(action));
        if let Some(callback) = callback {
            self.0.state.lock().receivers.push(Receiver {
                process: caller.process,
                user: caller.user,
                callback,
                filter,
                permission,
                is_exported: flags & EXPORTED_RECEIVER != 0,
            });
        }
        Ok(sticky)
    }

    fn unregister_receiver(&self, _: Caller, callback: Option<Binder>) -> Result<()> {
        let mut state = self.0.state.lock();
        state.receivers.retain(|receiver| Some(&receiver.callback) != callback.as_ref());
        Ok(())
    }

    fn broadcast_intent_with_feature(
        &self,
        caller: Caller,
        _: Option<Binder>,
        _: Option<String>,
        intent: Option<Intent>,
        mime_type: Option<String>,
        result_to: Option<Binder>,
        code: i32,
        text: Option<String>,
        extras: Option<Bundle>,
        _: Vec<String>,
        _: Vec<String>,
        _: Vec<String>,
        _: i32,
        _: Option<Bundle>,
        _: bool,
        _: bool,
        _: i32,
    ) -> Result<i32> {
        let Some(intent) = intent else {
            return Ok(-1);
        };
        self.0.broadcast(caller, &intent, mime_type.as_deref(), extras.as_ref());
        if let Some(result_to) = result_to {
            IIntentReceiverProxy(result_to).perform_receive(
                &Some(intent),
                &code,
                &text,
                &extras,
                &false,
                &false,
                &0,
            )?;
        }
        Ok(0)
    }

    fn finish_receiver(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: i32,
        _: Option<String>,
        _: Option<Bundle>,
        _: bool,
        _: i32,
    ) -> Result<()> {
        Ok(())
    }

    fn get_content_provider(
        &self,
        caller: Caller,
        _: Option<Binder>,
        _: Option<String>,
        authority: Option<String>,
        _: i32,
        _: bool,
    ) -> Result<Option<ContentProviderHolder>> {
        let authority = authority.unwrap_or_default();
        self.0.provider_holder(caller, &authority).map_err(into_exception)
    }

    fn publish_content_providers(
        &self,
        caller: Caller,
        _: Option<Binder>,
        providers: Vec<ContentProviderHolder>,
    ) -> Result<()> {
        let mut state = self.0.state.lock();
        if let Some(process) = state.processes.get_mut(caller.process) {
            for holder in providers {
                let (Some(authorities), Some(provider)) = (holder.info.authority, holder.provider)
                else {
                    continue;
                };
                for authority in authorities.split(';') {
                    process.providers.insert(authority.to_owned(), provider.clone());
                }
            }
            let known: Vec<_> = process.providers.keys().cloned().collect();
            state.provider_waits.retain(|wait| {
                let is_there = known.contains(&wait.authority);
                if is_there {
                    wait.changed.notify_all();
                }
                !is_there
            });
        }
        Ok(())
    }

    fn ref_content_provider(&self, _: Caller, _: Option<Binder>, _: i32, _: i32) -> Result<bool> {
        Ok(true)
    }

    fn remove_content_provider(&self, _: Caller, _: Option<Binder>, _: bool) -> Result<()> {
        Ok(())
    }

    fn start_service(
        &self,
        caller: Caller,
        _: Option<Binder>,
        intent: Option<Intent>,
        mime_type: Option<String>,
        _: bool,
        _: Option<String>,
        _: Option<String>,
        _: i32,
    ) -> Result<Option<ComponentName>> {
        let Some(intent) = intent else {
            return Ok(None);
        };
        let started = self.0.start_service(caller, intent, mime_type.as_deref());
        started.map_err(into_exception)
    }

    fn stop_service(
        &self,
        _: Caller,
        _: Option<Binder>,
        intent: Option<Intent>,
        mime_type: Option<String>,
        _: i32,
    ) -> Result<i32> {
        let found = intent.and_then(|intent| self.0.resolve_service(&intent, mime_type.as_deref()));
        let Some(info) = found else {
            return Ok(0);
        };
        let name = full_name(&info.component);
        let mut state = self.0.state.lock();
        let running = state.running.iter_mut().find(|running| running.name == name);
        let Some(running) = running else {
            return Ok(0);
        };
        running.is_started = false;
        let token = running.token.clone();
        self.0.stop_if_unused(&mut state, &token);
        Ok(1)
    }

    fn stop_service_token(
        &self,
        _: Caller,
        _: Option<ComponentName>,
        token: Option<Binder>,
        start: i32,
    ) -> Result<bool> {
        let Some(token) = token else {
            return Ok(false);
        };
        let mut state = self.0.state.lock();
        let running = state.running.iter_mut().find(|running| running.token == token);
        let Some(running) = running else {
            return Ok(false);
        };
        if start >= 0 && start != running.last_start {
            return Ok(false);
        }
        running.is_started = false;
        self.0.stop_if_unused(&mut state, &token);
        Ok(true)
    }

    fn bind_service(
        &self,
        caller: Caller,
        thread: Option<Binder>,
        token: Option<Binder>,
        intent: Option<Intent>,
        mime_type: Option<String>,
        connection: Option<Binder>,
        flags: i64,
        package: Option<String>,
        user: i32,
    ) -> Result<i32> {
        self.bind_service_instance(
            caller, thread, token, intent, mime_type, connection, flags, None, package, user,
        )
    }

    fn bind_service_instance(
        &self,
        caller: Caller,
        _: Option<Binder>,
        _: Option<Binder>,
        intent: Option<Intent>,
        mime_type: Option<String>,
        connection: Option<Binder>,
        flags: i64,
        _: Option<String>,
        _: Option<String>,
        _: i32,
    ) -> Result<i32> {
        let (Some(intent), Some(connection)) = (intent, connection) else {
            return Ok(0);
        };
        let is_bound = self.0.bind_to_service(caller, intent, mime_type, connection, flags)?;
        Ok(is_bound.into())
    }

    fn update_service_group(&self, _: Caller, _: Option<Binder>, _: i32, _: i32) -> Result<()> {
        Ok(())
    }

    fn unbind_service(&self, _: Caller, connection: Option<Binder>) -> Result<bool> {
        Ok(connection.is_some_and(|connection| self.0.unbind_from_service(&connection)))
    }

    fn publish_service(
        &self,
        _: Caller,
        token: Option<Binder>,
        bind: Option<Binder>,
        service: Option<Binder>,
    ) -> Result<()> {
        let (Some(token), Some(bind)) = (token, bind) else {
            return Ok(());
        };
        let mut state = self.0.state.lock();
        let running = state.running.iter_mut().find(|running| running.token == token);
        let Some(running) = running else {
            return Ok(());
        };
        let name = running.name.clone();
        if let Some(known) = running.binds.iter_mut().find(|known| known.token == bind) {
            known.answer = Some(service.clone());
        }
        let users: Vec<_> = state
            .bindings
            .iter()
            .filter(|binding| binding.bind == bind)
            .map(|binding| binding.connection.clone())
            .collect();
        drop(state);
        for connection in users {
            let connection = IServiceConnectionProxy(connection);
            if let Err(error) = connection.connected(&Some(name.clone()), &service, &None, &false) {
                tracing::debug!(%error, "failed to connect service");
            }
        }
        Ok(())
    }

    fn unbind_finished(&self, _: Caller, _: Option<Binder>, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn service_done_executing(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: i32,
        _: i32,
        _: i32,
    ) -> Result<()> {
        Ok(())
    }

    fn get_intent_sender_with_feature(
        &self,
        caller: Caller,
        kind: i32,
        package: Option<String>,
        _: Option<String>,
        activity: Option<Binder>,
        who: Option<String>,
        request: i32,
        intents: Vec<Intent>,
        mime_types: Vec<String>,
        flags: i32,
        _: Option<Bundle>,
        _: i32,
    ) -> Result<Option<Binder>> {
        let pending = Pending {
            system: Arc::clone(&self.0),
            kind,
            package: package.unwrap_or_default(),
            user: caller.user,
            intents,
            mime_types,
            flags,
            request,
            result_to: activity.map(|activity| (activity, who)),
            is_canceled: false.into(),
        };
        Ok(self.0.pending_intents.get(pending))
    }

    fn cancel_intent_sender(&self, _: Caller, sender: Option<Binder>) -> Result<()> {
        if let Some(pending) = sender.and_then(|sender| self.0.pending_intents.find(&sender)) {
            pending.is_canceled.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }

    fn send_intent_sender(
        &self,
        _: Caller,
        _: Option<Binder>,
        sender: Option<Binder>,
        _: Option<Binder>,
        code: i32,
        intent: Option<Intent>,
        _: Option<String>,
        finished: Option<Binder>,
        _: Option<String>,
        _: Option<Bundle>,
    ) -> Result<i32> {
        let pending = sender.and_then(|sender| self.0.pending_intents.find(&sender));
        Ok(pending.map_or(-1, |pending| pending.fire(code, intent, finished)))
    }
}

impl System {
    /// What was last told about something that lasts, such as the battery.
    pub(crate) fn sticky_intent(&self, action: &str) -> Option<Intent> {
        const BATTERY: &str = "android.intent.action.BATTERY_CHANGED";
        const PLUGGED_IN: i32 = 1;
        const FULL: i32 = 5;
        const GOOD: i32 = 2;
        if action != BATTERY {
            return None;
        }
        let mut intent = Intent::new(BATTERY);
        intent.extras = Some(
            Bundle::new()
                .with("present", Variant::Bool(true))
                .with("level", Variant::Int(100))
                .with("scale", Variant::Int(100))
                .with("status", Variant::Int(FULL))
                .with("health", Variant::Int(GOOD))
                .with("plugged", Variant::Int(PLUGGED_IN)),
        );
        Some(intent)
    }
}
