use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};
use std::time::Duration;

use rikka_android_binder::{Binder, Caller, Error, Exception, Result};
use rikka_android_gralloc::HARDWARE;
use rikka_android_interfaces::android::os::{
    IServiceCallbackProxy, IServiceManager, Service, ServiceWithMetadata,
};
use rikka_android_root::APP_START;
use rikka_sync::{Condvar, Mutex};

use crate::audio_service::{FLINGER, POLICY};
use crate::daemons::Daemons;
use crate::{Keeper, System};

#[derive(Clone, Debug)]
pub(crate) struct Services {
    known: Arc<Mutex<Known>>,
    added: Arc<Condvar>,
    daemons: Arc<Mutex<Daemons>>,
}

#[derive(Debug, Default)]
struct Known {
    services: BTreeMap<String, Binder>,
    waiting: Vec<(String, Binder)>,
    unready: BTreeMap<String, (Caller, Binder)>,
}

impl Services {
    pub(crate) fn new(keeper: Arc<dyn Keeper>) -> Self {
        Self {
            known: Arc::default(),
            added: Arc::default(),
            daemons: Arc::new(Mutex::new(Daemons::new(keeper))),
        }
    }

    pub(crate) fn process_ended(&self, process: i32) {
        for name in self.daemons.lock().ended(process) {
            self.known.lock().services.remove(*name);
        }
    }

    pub(crate) fn add(&self, name: &str, service: Binder) {
        let waiting: Vec<_> = {
            let mut known = self.known.lock();
            known.services.insert(name.to_owned(), service.clone());
            let of_name = known.waiting.iter().filter(|(wanted, _)| wanted == name);
            of_name.map(|(_, callback)| callback.clone()).collect()
        };
        self.added.notify_all();
        for callback in waiting {
            let told = IServiceCallbackProxy(callback.clone())
                .on_registration(&Some(name.to_owned()), &Some(service.clone()));
            if let Err(error) = told {
                tracing::debug!(%error, name, "failed to announce service");
                let mut known = self.known.lock();
                known.waiting.retain(|(_, waiting)| *waiting != callback);
            }
        }
    }

    fn hold_back(&self, name: String, owner: Caller, service: Binder) {
        self.known.lock().unready.insert(name, (owner, service));
    }

    fn let_go(&self) {
        let ready = std::mem::take(&mut self.known.lock().unready);
        for (name, (_, service)) in ready {
            self.add(&name, service);
        }
    }

    pub(crate) fn running(&self, name: &str) -> Option<Binder> {
        self.known.lock().services.get(name).cloned()
    }

    pub(crate) fn find(&self, name: &str, caller: Caller) -> Option<Binder> {
        let found = {
            let known = self.known.lock();
            let own = known
                .unready
                .get(name)
                .filter(|(owner, _)| owner.process == caller.process);
            known
                .services
                .get(name)
                .or(own.map(|(_, service)| service))
                .cloned()
        };
        if found.is_none() {
            match Daemons::serve(name) {
                true => self.daemons.lock().begin(name),
                false => tracing::debug!(name, "somebody looks for an unknown service"),
            }
        }
        found
    }

    pub(crate) fn wait_for(&self, name: &str) -> Option<Binder> {
        if let Some(found) = self.find(name, Caller::own()) {
            return Some(found);
        }
        let is_missing = |known: &mut Known| !known.services.contains_key(name);
        let known = self.known.lock();
        let waited = self.added.wait_timeout_while(known, PATIENCE, is_missing);
        waited.0.services.get(name).cloned()
    }
}

const PATIENCE: Duration = Duration::from_secs(10);

pub(crate) struct ServiceManager {
    pub(crate) services: Services,
    pub(crate) system: Weak<System>,
}

impl ServiceManager {
    fn service(&self, caller: Caller, name: Option<String>) -> Service {
        Service::ServiceWithMetadata(Some(ServiceWithMetadata {
            service: name.and_then(|name| self.services.find(&name, caller)),
            is_lazy_service: false,
        }))
    }
}

impl IServiceManager for ServiceManager {
    fn get_service(&self, caller: Caller, name: Option<String>) -> Result<Option<Binder>> {
        Ok(name.and_then(|name| self.services.find(&name, caller)))
    }

    fn check_service(&self, caller: Caller, name: Option<String>) -> Result<Option<Binder>> {
        self.get_service(caller, name)
    }

    fn get_service2(&self, caller: Caller, name: Option<String>) -> Result<Option<Service>> {
        Ok(Some(self.service(caller, name)))
    }

    fn check_service2(&self, caller: Caller, name: Option<String>) -> Result<Option<Service>> {
        Ok(Some(self.service(caller, name)))
    }

    fn list_services(&self, _: Caller, _: i32) -> Result<Vec<String>> {
        Ok(self
            .services
            .known
            .lock()
            .services
            .keys()
            .cloned()
            .collect())
    }

    fn register_for_notifications(
        &self,
        _: Caller,
        name: Option<String>,
        callback: Option<Binder>,
    ) -> Result<()> {
        let (Some(name), Some(callback)) = (name, callback) else {
            return Ok(());
        };
        let known = {
            let mut known = self.services.known.lock();
            known.waiting.push((name.clone(), callback.clone()));
            known.services.get(&name).cloned()
        };
        match known {
            Some(service) => {
                IServiceCallbackProxy(callback).on_registration(&Some(name), &Some(service))
            }
            None => Ok(()),
        }
    }

    fn unregister_for_notifications(
        &self,
        _: Caller,
        name: Option<String>,
        callback: Option<Binder>,
    ) -> Result<()> {
        self.services
            .known
            .lock()
            .waiting
            .retain(|(wanted, known)| {
                Some(wanted) != name.as_ref() || Some(known) != callback.as_ref()
            });
        Ok(())
    }

    fn is_declared(&self, _: Caller, name: Option<String>) -> Result<bool> {
        let is_mapper = |name: &str| name.strip_prefix("mapper/") == Some(HARDWARE);
        Ok(name.is_some_and(|name| {
            is_mapper(&name)
                || Daemons::serve(&name)
                || self.services.known.lock().services.contains_key(&name)
        }))
    }

    fn get_declared_instances(&self, _: Caller, interface: Option<String>) -> Result<Vec<String>> {
        let Some(interface) = interface else {
            return Ok(Vec::new());
        };
        let known = self.services.known.lock();
        let served = Daemons::names().map(str::to_owned);
        let names = known.services.keys().cloned().chain(served);
        let instances: BTreeSet<_> = names
            .filter_map(|name| Some(name.strip_prefix(&interface)?.strip_prefix('/')?.to_owned()))
            .collect();
        Ok(instances.into_iter().collect())
    }

    fn add_service(
        &self,
        caller: Caller,
        name: Option<String>,
        service: Option<Binder>,
        _: bool,
        _: i32,
    ) -> Result<()> {
        let (Some(name), Some(service)) = (name, service) else {
            return Err(Error::Parcel);
        };
        if caller.user >= APP_START {
            return Err(Error::exception(
                Exception::Security,
                "apps add no services",
            ));
        }
        if let Some(system) = self.system.upgrade() {
            system.sound_server_began(&name, &service);
        }
        match name.as_str() {
            FLINGER => self.services.hold_back(name, caller, service),
            POLICY => {
                self.services.add(&name, service);
                self.services.let_go();
            }
            _ => self.services.add(&name, service),
        }
        Ok(())
    }

    fn updatable_via_apex(&self, _: Caller, _: Option<String>) -> Result<Option<String>> {
        Ok(None)
    }
}
