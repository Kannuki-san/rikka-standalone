use std::cmp::Reverse;
use std::os::fd::AsFd as _;
use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Exception, Result, Value as _, Writer};
use rikka_android_interfaces::android::app::{IApplicationThreadProxy, IServiceConnectionProxy};
use rikka_android_root::{APP_START, ISOLATED_START, MEDIA_GROUP};
use rikka_android_types::{
    ApplicationInfo, Bundle, CameraCompatibilityInfo, CompatibilityInfo, ProviderInfo,
    ProviderInfoList, Variant,
};

use crate::activities::Stage;
use crate::packages::{ANY_USER_GRANT, IS_SYSTEM, NO_DETAILS, TRANSLATED_PROCESSOR, make_folders};
use crate::processes::Process;
use crate::running_services::make_service;
use crate::system::State;
use crate::{Error, Start, System};

const PROGRAM: &str = "/system/bin/app_process64";
const CLASSES: &str = "-Djava.class.path=/system/framework/rikka.jar";
const MAIN_CLASS: &str = "sh.rikka.App";
const TRANSLATING: [&str; 2] = ["-XX:NativeBridge=librikka_bridge.so", "-Xforce-nb-testing"];
const NETWORK_GROUP: u32 = 3003;
const EVERYBODY: u32 = 9997;
const WRITES_MEDIA: &str = "android.permission.WRITE_MEDIA_STORAGE";
const CACHE_OFFSET: u32 = 10_000;
const SHARED_OFFSET: u32 = 40_000;
const ISOLATED_COUNT: u32 = 10_000;
const SECONDS_24: &str = "24";

impl System {
    pub(crate) fn isolated_user(&self, state: &State) -> u32 {
        loop {
            let user = ISOLATED_START + self.next_identity() as u32 % ISOLATED_COUNT;
            if state.processes.all().all(|(_, known)| known.user != user) {
                return user;
            }
        }
    }

    pub(crate) fn start_process(
        &self,
        state: &mut State,
        name: &str,
        application: &ApplicationInfo,
        user: u32,
    ) -> Result<i32, Error> {
        let package = application.item.package_name.as_deref();
        if let Some(package) = package.filter(|_| application.flags & IS_SYSTEM != 0) {
            make_folders(&*self.keeper, package, application.uid as u32)?;
        }
        let own = user.saturating_sub(APP_START);
        let is_for_media = package.is_some_and(|package| {
            let packages = self.packages.lock();
            packages
                .get(package)
                .is_some_and(|app| app.is_granted(WRITES_MEDIA))
        });
        let mut groups = match user {
            ISOLATED_START.. => vec![EVERYBODY],
            _ => vec![
                NETWORK_GROUP,
                EVERYBODY,
                APP_START + CACHE_OFFSET + own,
                APP_START + SHARED_OFFSET + own,
            ],
        };
        groups.extend(is_for_media.then_some(MEDIA_GROUP));
        let is_translated = application.primary_abi.as_deref() == Some(TRANSLATED_PROCESSOR);
        let start = Start {
            user,
            groups,
            program: PROGRAM.to_owned(),
            arguments: is_translated
                .then_some(TRANSLATING)
                .into_iter()
                .flatten()
                .map(str::to_owned)
                .chain([
                    CLASSES.to_owned(),
                    "/system/bin".to_owned(),
                    "--application".to_owned(),
                    format!("--nice-name={name}"),
                    MAIN_CLASS.to_owned(),
                    format!("seq={}", self.next_identity()),
                ])
                .collect(),
        };
        let number = self.keeper.start(start)?;
        tracing::info!(name, number, user, "started process");
        state.processes.add(
            number,
            Process {
                name: name.to_owned(),
                application: application.clone(),
                user,
                thread: None,
                providers: Default::default(),
            },
        );
        Ok(number)
    }

    pub(crate) fn attach(self: &Arc<Self>, caller: Caller, thread: Binder) -> Result<()> {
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
        let app = self.packages.lock().get(process.package()).cloned();
        let Some(app) = app else {
            return Err(rikka_android_binder::Error::Dead);
        };
        let providers = app.manifest.providers.iter().filter(|provider| {
            let component = &provider.info.component;
            !process.is_isolated()
                && app.is_enabled(component)
                && component.process_name.as_deref() == Some(&process.name)
        });
        let mut providers: Vec<_> = providers
            .map(|provider| app.provider(&provider.info, NO_DETAILS))
            .collect();
        providers.sort_by_key(|provider| Reverse(provider.init_order));
        self.bind_application(&thread, &process.name, &process.application, providers)?;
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
        self.deliver_waiting(&mut state, caller.process, &thread);
        drop(state);
        self.lifetimes.look_again();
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
        let disabled = self.changes.disabled_for(application.target_sdk);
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
            parcel.list(disabled, Writer::i64);
            (0..2).for_each(|_| parcel.i32(0));
            parcel.bool(false);
            nothing(parcel);
            parcel.file(self.shared_memory.as_fd());
            parcel.i64(0);
            parcel.i64(0);
        });
        result.map(|_| ())
    }

    pub(crate) fn end_process(self: &Arc<Self>, number: i32) {
        if let Err(error) = self.keeper.kill(number) {
            tracing::debug!(%error, number, "process is gone already");
        }
        self.forget_process(number);
    }

    pub(crate) fn forget_process(self: &Arc<Self>, number: i32) {
        self.forget_writing(number);
        self.copied.lock().forget_process(number);
        self.alarms.forget_process(number);
        self.focus.forget_process(number);
        self.connectivity.lock().forget_process(number);
        self.gamepads.forget_process(number);
        self.observers.forget_process(number);
        self.syncs.forget_process(number);
        self.installations.forget_process(number);
        let mut state = self.state.lock();
        let Some(process) = state.processes.remove(number) else {
            return;
        };
        tracing::info!(name = process.name, number, "process ended");
        if state
            .processes
            .all()
            .all(|(_, other)| other.user != process.user)
        {
            self.uri_grants.lock().rest(process.user);
        }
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
        layers
            .into_iter()
            .for_each(|layer| state.surfaces.remove(layer));
        state.surfaces.drop_abandoned();
        state.windows.retain(|window| window.process != number);
        state.display_listeners.remove(&number);
        state
            .receivers
            .retain(|receiver| receiver.process != number);
        state
            .provider_uses
            .retain(|usage| usage.user != number && usage.host != number);
        self.providers_changed.notify_all();
        state
            .waiting_broadcasts
            .retain(|waiting| waiting.process != number);
        let dead: Vec<_> = state
            .running
            .iter()
            .filter(|service| service.process == number)
            .cloned()
            .collect();
        state.running.retain(|service| service.process != number);
        let mut told = Vec::new();
        for service in dead {
            let users = state
                .bindings
                .iter()
                .filter(|binding| binding.service == service.token);
            for binding in users {
                told.push((binding.connection.clone(), service.name.clone()));
            }
            state
                .bindings
                .retain(|binding| binding.service != service.token);
        }
        self.unbind(&mut state, |binding| binding.process == number);
        self.show(&mut state);
        drop(state);
        for (connection, name) in told {
            let connection = IServiceConnectionProxy(connection);
            if let Err(error) = connection.connected(&Some(name), &None, &None, &true) {
                tracing::debug!(%error, "failed to tell of the end of a service");
            }
        }
    }

    pub(crate) fn is_permitted(&self, permission: &str, user: u32) -> bool {
        if user <= ANY_USER_GRANT {
            return true;
        }
        let packages = self.packages.lock();
        packages.of_user(user).any(|app| app.is_granted(permission))
    }

    pub(crate) fn label_of(&self, package: &str) -> Option<String> {
        let device = self.device.lock().clone();
        self.packages.lock().get(package)?.label(&device)
    }

    pub(crate) fn packages_of(&self, user: u32) -> Vec<String> {
        let packages = self.packages.lock();
        packages
            .of_user(user)
            .map(|app| app.name().to_owned())
            .collect()
    }

    pub(crate) fn package_of(&self, user: u32) -> Option<String> {
        let packages = self.packages.lock();
        packages
            .all()
            .find(|app| app.user() == user)
            .map(|app| app.name().to_owned())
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
