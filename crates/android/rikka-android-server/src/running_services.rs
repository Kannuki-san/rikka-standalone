use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Exception, Result};
use rikka_android_interfaces::android::app::{IApplicationThreadProxy, IServiceConnectionProxy};
use rikka_android_types::{ComponentInfo, ComponentName, Intent, Notification, ServiceInfo};

use crate::activities::Token;
use crate::activity_task_manager::into_exception;
use crate::app_processes::compatibility;
use crate::packages::ANY_USER_GRANT;
use crate::system::State;
use crate::{Error, System};

const BOUND: i32 = 5;

pub(crate) const CREATES: i64 = 1;
/// The app wants the service of another one to be its own, by both numbers
/// Android has for it.
const TAKES_FROM_OTHERS: i64 = 1 << 31 | 1 << 62;
const IS_ISOLATED: i32 = 1 << 1;
const IS_EXTERNAL: i32 = 1 << 2;

/// The service an app wants to use.
#[derive(Clone, Debug, Default)]
pub(crate) struct Wanted {
    pub(crate) intent: Intent,
    pub(crate) mime_type: Option<String>,
    /// Tells services apart that run more than once.
    pub(crate) instance: Option<String>,
    /// The package a service of another app is to belong to.
    pub(crate) taker: Option<String>,
}

impl Wanted {
    pub(crate) fn new(intent: Intent) -> Self {
        Self {
            intent,
            ..Self::default()
        }
    }

    /// A service an app binds with these flags.
    pub(crate) fn bound(mut self, flags: i64, by: Option<String>) -> Self {
        self.taker = by.filter(|_| flags & TAKES_FROM_OTHERS != 0);
        self
    }
}

/// A service that runs in a process.
#[derive(Clone, Debug)]
pub(crate) struct Running {
    pub(crate) token: Binder,
    pub(crate) name: ComponentName,
    pub(crate) info: ServiceInfo,
    instance: Option<String>,
    pub(crate) process: i32,
    pub(crate) is_made: bool,
    pub(crate) is_started: bool,
    /// Whether the person knows of it through a notification.
    pub(crate) is_foreground: bool,
    pub(crate) last_start: i32,
    /// Intents that wait until the service is made.
    pub(crate) starts: Vec<Intent>,
    /// What it answered to those who bound it, by the intent they used.
    pub(crate) binds: Vec<Bind>,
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
    pub(crate) service: Binder,
    pub(crate) bind: Binder,
    pub(crate) connection: Binder,
    pub(crate) process: i32,
}

impl Running {
    fn is(&self, name: &ComponentName, wanted: &Wanted) -> bool {
        self.name == *name && self.instance == wanted.instance
    }
}

fn refused(why: &str) -> rikka_android_binder::Error {
    rikka_android_binder::Error::exception(Exception::Security, why)
}

pub(crate) fn same_intent(one: &Intent, other: &Intent) -> bool {
    one.action == other.action
        && one.data == other.data
        && one.mime_type == other.mime_type
        && one.package == other.package
        && one.component == other.component
        && one.identifier == other.identifier
        && one.categories == other.categories
}

pub(crate) fn full_name(info: &ComponentInfo) -> ComponentName {
    ComponentName {
        package: info.item.package_name.clone().unwrap_or_default(),
        class: info.item.name.clone().unwrap_or_default(),
    }
}

impl System {
    /// Finds the service that is wanted. One of another app that is taken from it
    /// has the package and the user of who takes it, but its own code.
    fn wanted_service(&self, caller: Caller, wanted: &Wanted) -> Result<Option<ServiceInfo>> {
        let found = self.resolve_service(&wanted.intent, wanted.mime_type.as_deref());
        let (Some(mut info), Some(taker)) = (found.clone(), &wanted.taker) else {
            return Ok(found);
        };
        const NEEDED: i32 = IS_ISOLATED | IS_EXTERNAL;
        if info.flags & NEEDED != NEEDED || !info.component.is_exported {
            return Err(refused("service cannot be taken from its app"));
        }
        let is_own = self
            .packages
            .lock()
            .get(taker)
            .is_some_and(|app| app.user() == caller.user);
        if !is_own {
            return Err(refused("package belongs to another app"));
        }
        let component = &mut info.component;
        component.application.uid = caller.user as i32;
        component.application.item.package_name = Some(taker.clone());
        component.item.package_name = Some(taker.clone());
        Ok(Some(info))
    }

    /// Lets a service open what it is given.
    fn hand_to_service(self: &Arc<Self>, caller: Caller, wanted: &Wanted) -> Result<()> {
        if let Some(info) = self.wanted_service(caller, wanted)? {
            let user = info.component.application.uid as u32;
            self.let_open_all(caller.user, user, &wanted.intent);
        }
        Ok(())
    }

    /// Finds the service an intent means, and lets it run.
    fn run_service(
        self: &Arc<Self>,
        state: &mut State,
        caller: Caller,
        wanted: &Wanted,
    ) -> Result<Option<Binder>, Error> {
        let Some(info) = self.wanted_service(caller, wanted)? else {
            let intent = &wanted.intent;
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
            return Err(refused("service is not open to other apps").into());
        }
        let name = full_name(&info.component);
        if let Some(running) = state
            .running
            .iter()
            .find(|running| running.is(&name, wanted))
        {
            return Ok(Some(running.token.clone()));
        }
        let process_name = info.component.process_name.clone().unwrap_or_default();
        let process = if info.flags & IS_ISOLATED != 0 {
            let instance = wanted.instance.as_deref().unwrap_or(&name.class);
            let process_name = format!("{process_name}:{instance}");
            let user = self.isolated_user(state);
            self.start_process(state, &process_name, &application, user)?
        } else {
            match state.processes.find(&process_name, user) {
                Some((number, _)) => number,
                None => self.start_process(state, &process_name, &application, user)?,
            }
        };
        let token = Binder::new(Token("android.app.IServiceToken"));
        state.running.push(Running {
            token: token.clone(),
            name,
            info,
            instance: wanted.instance.clone(),
            process,
            is_made: false,
            is_started: false,
            is_foreground: false,
            last_start: 0,
            starts: Vec::new(),
            binds: Vec::new(),
        });
        let thread = state
            .processes
            .get(process)
            .and_then(|process| process.thread.clone());
        if let Some(thread) = thread {
            make_service(state, &token, &thread);
        }
        Ok(Some(token))
    }

    pub(crate) fn start_service(
        self: &Arc<Self>,
        caller: Caller,
        intent: Intent,
        mime_type: Option<&str>,
    ) -> Result<Option<ComponentName>, Error> {
        let wanted = Wanted {
            mime_type: mime_type.map(str::to_owned),
            ..Wanted::new(intent)
        };
        self.hand_to_service(caller, &wanted)?;
        let mut state = self.state.lock();
        let Some(token) = self.run_service(&mut state, caller, &wanted)? else {
            return Ok(None);
        };
        let Some(running) = state
            .running
            .iter_mut()
            .find(|running| running.token == token)
        else {
            return Ok(None);
        };
        running.is_started = true;
        running.starts.push(wanted.intent);
        let name = running.name.clone();
        if running.is_made {
            deliver_starts(&mut state, &token);
        }
        Ok(Some(name))
    }

    /// Ends a service nobody needs any more.
    fn stop_if_unused(&self, state: &mut State, token: &Binder) {
        let is_used = state
            .bindings
            .iter()
            .any(|binding| binding.service == *token);
        let Some(at) = state
            .running
            .iter()
            .position(|running| running.token == *token)
        else {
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

    /// Lets somebody hear of a service, which is started for that if `flags` say
    /// so. Tells whether there is one.
    pub(crate) fn bind_to_service(
        self: &Arc<Self>,
        caller: Caller,
        wanted: Wanted,
        connection: Binder,
        flags: i64,
    ) -> Result<bool> {
        self.hand_to_service(caller, &wanted)?;
        let mut state = self.state.lock();
        let is_running = self
            .wanted_service(caller, &wanted)?
            .is_some_and(|info| {
                let name = full_name(&info.component);
                state
                    .running
                    .iter()
                    .any(|running| running.is(&name, &wanted))
            });
        if !is_running && flags & CREATES == 0 {
            return Ok(false);
        }
        let found = self
            .run_service(&mut state, caller, &wanted)
            .map_err(into_exception)?;
        let Some(service) = found else {
            return Ok(false);
        };
        let running = state
            .running
            .iter_mut()
            .find(|running| running.token == service);
        let Some(running) = running else {
            return Ok(false);
        };
        let process = running.process;
        let known = running
            .binds
            .iter()
            .find(|bind| same_intent(&bind.intent, &wanted.intent))
            .cloned();
        let is_new = known.is_none();
        let bind = known.unwrap_or_else(|| Bind {
            token: Binder::new(Token("android.app.IBindToken")),
            intent: wanted.intent,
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
            drop(state);
            IServiceConnectionProxy(connection).connected(&Some(name), &answer, &None, &false)?;
        } else if is_new && is_made {
            let thread = state
                .processes
                .get(process)
                .and_then(|process| process.thread.as_ref());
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
        drop(state);
        self.lifetimes.look_again();
        !services.is_empty()
    }

    /// Lets a service go on while nothing of its app is shown, for as long as a
    /// notification tells of it.
    pub(crate) fn set_foreground(&self, token: &Binder, notification: Option<(i32, &Notification)>) {
        let mut state = self.state.lock();
        let mut running = state.running.iter_mut();
        let Some(running) = running.find(|running| running.token == *token) else {
            return;
        };
        running.is_foreground = notification.is_some();
        let package = running.name.package.clone();
        drop(state);
        if let Some((number, said)) = notification {
            self.notify(&package, None, number, said);
        }
        self.lifetimes.look_again();
    }

    /// Tells those who bound a service what it answered them.
    pub(crate) fn publish_service(&self, token: &Binder, bind: &Binder, service: &Option<Binder>) {
        let mut state = self.state.lock();
        let running = state
            .running
            .iter_mut()
            .find(|running| running.token == *token);
        let Some(running) = running else {
            return;
        };
        let name = running.name.clone();
        if let Some(known) = running.binds.iter_mut().find(|known| known.token == *bind) {
            known.answer = Some(service.clone());
        }
        let users: Vec<_> = state
            .bindings
            .iter()
            .filter(|binding| binding.bind == *bind)
            .map(|binding| binding.connection.clone())
            .collect();
        drop(state);
        for connection in users {
            let connection = IServiceConnectionProxy(connection);
            if let Err(error) = connection.connected(&Some(name.clone()), service, &None, &false) {
                tracing::debug!(%error, "failed to connect service");
            }
        }
    }

    /// Ends what was started of the service `is_meant` finds, unless others use
    /// it. Tells whether there was one.
    pub(crate) fn stop_service(&self, is_meant: impl Fn(&Running) -> bool) -> bool {
        let mut state = self.state.lock();
        let Some(running) = state.running.iter_mut().find(|running| is_meant(running)) else {
            return false;
        };
        running.is_started = false;
        let token = running.token.clone();
        self.stop_if_unused(&mut state, &token);
        drop(state);
        self.lifetimes.look_again();
        true
    }
}

pub(crate) fn make_service(state: &mut State, token: &Binder, thread: &IApplicationThreadProxy) {
    let Some(running) = state
        .running
        .iter_mut()
        .find(|running| running.token == *token)
    else {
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
    let Some(running) = state
        .running
        .iter_mut()
        .find(|running| running.token == *token)
    else {
        return;
    };
    let starts = std::mem::take(&mut running.starts);
    if starts.is_empty() {
        return;
    }
    let first = running.last_start + 1;
    running.last_start += starts.len() as i32;
    let process = running.process;
    let thread = state
        .processes
        .get(process)
        .and_then(|process| process.thread.as_ref());
    let Some(thread) = thread else {
        return;
    };
    let told = thread.schedule_service_args(
        &Some(token.clone()),
        &Some(rikka_android_types::ParceledList::new(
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
        )),
    );
    if let Err(error) = told {
        tracing::warn!(%error, "failed to start service");
    }
}
