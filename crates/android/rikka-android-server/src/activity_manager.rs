use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Error, Exception, Reader, Result, Writer};
use rikka_android_interfaces::android::app::IActivityManager;
use rikka_android_interfaces::android::content::IIntentReceiverProxy;
use rikka_android_types::{
    Bundle, ComponentName, Configuration, ContentProviderHolder, Intent, IntentFilter,
    Notification, Uri,
};
use rikka_sync::Mutex;

use crate::System;
use crate::activity_task_manager::into_exception;
use crate::broadcasts::Receiver;
use crate::packages::ANY_USER_GRANT;
use crate::pending_intents::{CANCELED, Content, Firing, Pending};
use crate::running_services::{Wanted, full_name};
use crate::system::State;
use crate::uri_grants::{READ, WRITE};

const PRESENT: i32 = 1;
const GRANTED: i32 = 0;
const DENIED: i32 = -1;
const EXPORTED_RECEIVER: i32 = 2;

pub(crate) struct ActivityManager(pub(crate) Arc<System>);

impl IActivityManager for ActivityManager {
    fn attach_application(&self, caller: Caller, thread: Option<Binder>, _: i64) -> Result<()> {
        self.0
            .attach(caller, thread.ok_or(rikka_android_binder::Error::Parcel)?)
    }

    fn finish_attach_application(&self, _: Caller, _: i64, _: i64) -> Result<()> {
        Ok(())
    }

    fn check_permission(
        &self,
        _: Caller,
        permission: Option<String>,
        _: i32,
        user: i32,
    ) -> Result<i32> {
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

    fn get_running_app_processes(
        &self,
        caller: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        let state = self.0.state.lock();
        let own = state
            .processes
            .all()
            .filter(|(_, process)| process.user == caller.user || caller.user <= ANY_USER_GRANT);
        let own: Vec<_> = own.map(|(number, _)| number).collect();
        answer.list(own, |answer, number| {
            answer.i32(PRESENT);
            write_process(answer, &state, number);
        });
        Ok(())
    }

    fn get_my_memory_state(
        &self,
        caller: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        answer.i32(PRESENT);
        write_process(answer, &self.0.state.lock(), caller.process);
        Ok(())
    }

    fn set_render_thread(&self, _: Caller, _: i32) -> Result<()> {
        Ok(())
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

    fn handle_application_crash(
        &self,
        caller: Caller,
        data: &mut Reader,
        _: &mut Writer,
    ) -> Result<()> {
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
        self.0.end_process(caller.process);
        Ok(())
    }

    fn handle_application_wtf(
        &self,
        caller: Caller,
        data: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        let _app = data.binder()?;
        let tag = data.optional_string()?;
        tracing::warn!(
            process = caller.process,
            ?tag,
            "app met what should never happen"
        );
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
        state
            .receivers
            .retain(|receiver| Some(&receiver.callback) != callback.as_ref());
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
        self.0
            .broadcast(caller, &intent, mime_type.as_deref(), extras.as_ref());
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

    fn check_uri_permission(
        &self,
        _: Caller,
        address: Option<Uri>,
        _: i32,
        user: i32,
        modes: i32,
        _: i32,
        _: Option<Binder>,
    ) -> Result<i32> {
        let address = address.unwrap_or_default();
        Ok(
            match self
                .0
                .may_open(&address, user as u32, modes & (READ | WRITE))
            {
                true => GRANTED,
                false => DENIED,
            },
        )
    }

    fn check_uri_permissions(
        &self,
        caller: Caller,
        addresses: Vec<Uri>,
        process: i32,
        user: i32,
        modes: i32,
        person: i32,
        token: Option<Binder>,
    ) -> Result<Vec<i32>> {
        let results = addresses.into_iter().map(|address| {
            let token = token.clone();
            self.check_uri_permission(caller, Some(address), process, user, modes, person, token)
        });
        results.collect()
    }

    fn grant_uri_permission(
        &self,
        caller: Caller,
        _: Option<Binder>,
        package: Option<String>,
        address: Option<Uri>,
        modes: i32,
        _: i32,
    ) -> Result<()> {
        let package = package.unwrap_or_default();
        let to = self.0.packages.lock().get(&package).map(|app| app.user());
        let (Some(to), Some(address)) = (to, address) else {
            return Ok(());
        };
        match self.0.let_open(caller.user, to, &address, modes) {
            true => Ok(()),
            false => Err(Error::exception(
                Exception::Security,
                format!("app does not have permission to {}", address.0),
            )),
        }
    }

    fn revoke_uri_permission(
        &self,
        caller: Caller,
        _: Option<Binder>,
        package: Option<String>,
        address: Option<Uri>,
        modes: i32,
        _: i32,
    ) -> Result<()> {
        let address = address.unwrap_or_default();
        self.0
            .no_longer_let(caller, package.as_deref(), &address, modes);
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
        self.0
            .provider_holder(caller, &authority)
            .map_err(into_exception)
    }

    fn publish_content_providers(
        &self,
        caller: Caller,
        _: Option<Binder>,
        providers: Vec<ContentProviderHolder>,
    ) -> Result<()> {
        self.0.publish_providers(caller.process, providers);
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

    fn set_service_foreground(&self, _: Caller, data: &mut Reader, _: &mut Writer) -> Result<()> {
        let _name: Option<ComponentName> = rikka_android_binder::Value::read(data)?;
        let (token, number) = (data.binder()?, data.i32()?);
        let notification = data.optional(Notification::read)?;
        if let Some(token) = token {
            let shown = notification.as_ref().filter(|_| number != 0);
            self.0
                .set_foreground(&token, shown.map(|said| (number, said)));
        }
        Ok(())
    }

    fn get_foreground_service_type(
        &self,
        _: Caller,
        _: Option<ComponentName>,
        token: Option<Binder>,
    ) -> Result<i32> {
        let state = self.0.state.lock();
        let mut running = state.running.iter();
        let found = running.find(|running| Some(&running.token) == token.as_ref());
        Ok(found.is_some_and(|running| running.is_foreground).into())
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
        Ok(self.0.stop_service(|running| running.name == name).into())
    }

    fn stop_service_token(
        &self,
        _: Caller,
        _: Option<ComponentName>,
        token: Option<Binder>,
        start: i32,
    ) -> Result<bool> {
        let is_stopped = token.is_some_and(|token| {
            self.0.stop_service(|running| {
                running.token == token && (start < 0 || start == running.last_start)
            })
        });
        Ok(is_stopped)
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
        instance: Option<String>,
        package: Option<String>,
        _: i32,
    ) -> Result<i32> {
        let (Some(intent), Some(connection)) = (intent, connection) else {
            return Ok(0);
        };
        let wanted = Wanted {
            mime_type,
            instance,
            ..Wanted::new(intent)
        };
        let wanted = wanted.bound(flags, package);
        let is_bound = self.0.bind_to_service(caller, wanted, connection, flags)?;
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
        self.0.publish_service(&token, &bind, &service);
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
            content: Mutex::new(Content {
                intents,
                mime_types,
            }),
            flags,
            request,
            result_to: activity.map(|activity| (activity, who)),
            is_canceled: false.into(),
        };
        Ok(self.0.pending_intents.get(pending))
    }

    fn register_intent_sender_cancel_listener_ex(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: Option<Binder>,
    ) -> Result<bool> {
        Ok(true)
    }

    fn handle_application_strict_mode_violation(
        &self,
        _: Caller,
        _: &mut Reader,
        _: &mut Writer,
    ) -> Result<()> {
        Ok(())
    }

    fn get_info_for_intent_sender(
        &self,
        _: Caller,
        data: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        let sender = data.binder()?;
        let found = sender.and_then(|sender| self.0.pending_intents.find(&sender));
        answer.optional(Some(found), |answer, found| {
            Pending::describe(found.as_deref(), answer)
        });
        Ok(())
    }

    fn cancel_intent_sender(&self, _: Caller, sender: Option<Binder>) -> Result<()> {
        if let Some(canceled) = sender.and_then(|sender| self.0.pending_intents.find(&sender)) {
            let is_canceled = |own: &Pending| std::ptr::eq(own, &*canceled);
            self.0.pending_intents.forget(is_canceled);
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
        let firing = Firing {
            code,
            filling: intent,
            finished,
            ..Firing::default()
        };
        Ok(pending.map_or(CANCELED, |pending| pending.fire(firing)))
    }
}

fn write_process(answer: &mut Writer, state: &State, number: i32) {
    const FOREGROUND: i32 = 100;
    const FOREGROUND_SERVICE: i32 = 125;
    const CACHED: i32 = 400;
    const TOP: i32 = 2;
    const SERVICE: i32 = 4;
    const EMPTY: i32 = 19;
    let mut activities = state.tasks.activities();
    let mut services = state.running.iter();
    let is_shown = activities.any(|activity| activity.process == number);
    let serves = services.any(|service| service.process == number && service.is_foreground);
    let (importance, process_state) = match (is_shown, serves) {
        (true, _) => (FOREGROUND, TOP),
        (_, true) => (FOREGROUND_SERVICE, SERVICE),
        _ => (CACHED, EMPTY),
    };
    let process = state.processes.get(number);
    answer.sized(|answer| {
        answer.optional_string(process.map(|process| process.name.as_str()));
        answer.i32(number);
        answer.i32(process.map_or(0, |process| process.user as i32));
        answer.list(process, |answer, process| {
            answer.string(process.package());
        });
        answer.i32(0);
        answer.i32(0);
        answer.i32(0);
        answer.i32(importance);
        answer.i32(0);
        answer.i32(0);
        answer.i32(0);
        answer.optional_string(None);
        answer.i32(0);
        answer.i32(process_state);
        answer.bool(is_shown);
        answer.i64(0);
    });
}
