use std::collections::BTreeMap;
use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Error, Exception, Result};
use rikka_android_gralloc::HARDWARE;
use rikka_android_interfaces::android::os::{
    IServiceCallbackProxy, IServiceManager, Service, ServiceWithMetadata,
};
use rikka_android_root::APP_START;
use rikka_sync::Mutex;

use crate::Keeper;
use crate::daemons::Daemons;

/// The services programs find by name.
#[derive(Clone, Debug)]
pub(crate) struct Services {
    known: Arc<Mutex<Known>>,
    daemons: Arc<Mutex<Daemons>>,
}

#[derive(Debug, Default)]
struct Known {
    services: BTreeMap<String, Binder>,
    waiting: Vec<(String, Binder)>,
}

impl Services {
    pub(crate) fn new(keeper: Arc<dyn Keeper>) -> Self {
        Self {
            known: Arc::default(),
            daemons: Arc::new(Mutex::new(Daemons::new(keeper))),
        }
    }

    /// Forgets what a program served that has ended.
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
        for callback in waiting {
            let told = IServiceCallbackProxy(callback)
                .on_registration(&Some(name.to_owned()), &Some(service.clone()));
            if let Err(error) = told {
                tracing::debug!(%error, name, "failed to announce service");
            }
        }
    }

    pub(crate) fn find(&self, name: &str) -> Option<Binder> {
        let found = self.known.lock().services.get(name).cloned();
        if found.is_none() {
            match Daemons::serve(name) {
                true => self.daemons.lock().begin(name),
                false => tracing::debug!(name, "somebody looks for an unknown service"),
            }
        }
        found
    }
}

pub(crate) struct ServiceManager(pub(crate) Services);

impl ServiceManager {
    fn service(&self, name: Option<String>) -> Service {
        Service::ServiceWithMetadata(Some(ServiceWithMetadata {
            service: name.and_then(|name| self.0.find(&name)),
            is_lazy_service: false,
        }))
    }
}

impl IServiceManager for ServiceManager {
    fn get_service(&self, _: Caller, name: Option<String>) -> Result<Option<Binder>> {
        Ok(name.and_then(|name| self.0.find(&name)))
    }

    fn check_service(&self, caller: Caller, name: Option<String>) -> Result<Option<Binder>> {
        self.get_service(caller, name)
    }

    fn get_service2(&self, _: Caller, name: Option<String>) -> Result<Option<Service>> {
        Ok(Some(self.service(name)))
    }

    fn check_service2(&self, _: Caller, name: Option<String>) -> Result<Option<Service>> {
        Ok(Some(self.service(name)))
    }

    fn list_services(&self, _: Caller, _: i32) -> Result<Vec<String>> {
        Ok(self.0.known.lock().services.keys().cloned().collect())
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
            let mut known = self.0.known.lock();
            known.waiting.push((name.clone(), callback.clone()));
            known.services.get(&name).cloned()
        };
        match known {
            Some(service) => IServiceCallbackProxy(callback).on_registration(&Some(name), &Some(service)),
            None => Ok(()),
        }
    }

    fn unregister_for_notifications(
        &self,
        _: Caller,
        name: Option<String>,
        callback: Option<Binder>,
    ) -> Result<()> {
        self.0.known.lock()
            .waiting
            .retain(|(wanted, known)| Some(wanted) != name.as_ref() || Some(known) != callback.as_ref());
        Ok(())
    }

    fn is_declared(&self, _: Caller, name: Option<String>) -> Result<bool> {
        let is_mapper = |name: &str| name.strip_prefix("mapper/") == Some(HARDWARE);
        Ok(name.is_some_and(|name| {
            is_mapper(&name) || Daemons::serve(&name) || self.0.known.lock().services.contains_key(&name)
        }))
    }

    fn get_declared_instances(&self, _: Caller, interface: Option<String>) -> Result<Vec<String>> {
        let Some(interface) = interface else {
            return Ok(Vec::new());
        };
        let known = self.0.known.lock();
        let instances = known
            .services
            .keys()
            .filter_map(|name| name.strip_prefix(&interface)?.strip_prefix('/'));
        Ok(instances.map(str::to_owned).collect())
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
            return Err(Error::exception(Exception::Security, "apps add no services"));
        }
        self.0.add(&name, service);
        Ok(())
    }

    fn updatable_via_apex(&self, _: Caller, _: Option<String>) -> Result<Option<String>> {
        Ok(None)
    }
}
