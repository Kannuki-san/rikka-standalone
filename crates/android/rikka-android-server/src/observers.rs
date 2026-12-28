use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Result};
use rikka_android_interfaces::android::content::IContentService;
use rikka_android_interfaces::android::database::IContentObserverProxy;
use rikka_android_types::Uri;
use rikka_sync::Mutex;

use crate::System;

const ME: i32 = 0;

/// Somebody who hears when content changes.
#[derive(Clone, Debug)]
struct Observer {
    address: String,
    hears_of_parts: bool,
    callback: IContentObserverProxy,
}

/// Who hears of the content of providers.
#[derive(Debug, Default)]
pub(crate) struct Observers(Mutex<Vec<Observer>>);

pub(crate) fn is_inside(address: &str, folder: &str) -> bool {
    let rest = address.strip_prefix(folder.trim_end_matches('/'));
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']))
}

impl Observer {
    fn hears_of(&self, address: &str) -> bool {
        address == self.address
            || self.hears_of_parts && is_inside(address, &self.address)
            || is_inside(&self.address, address)
    }
}

impl Observers {
    /// Tells everybody but `except` that content has changed.
    fn tell(&self, addresses: &[Uri], except: Option<&Binder>, flags: i32) {
        self.0.lock().retain(|observer| {
            let heard = addresses
                .iter()
                .filter(|address| observer.hears_of(&address.0));
            let heard: Vec<_> = heard.cloned().collect();
            if heard.is_empty() || Some(&observer.callback.0) == except {
                return true;
            }
            observer
                .callback
                .on_change_etc(&false, &heard, &flags, &ME)
                .is_ok()
        });
    }
}

impl System {
    /// Tells everybody who watches it that something of ours has changed.
    pub(crate) fn content_changed(&self, address: &Uri) {
        let addresses = std::slice::from_ref(address);
        self.observers.tell(addresses, None, 0);
        self.jobs.content_changed(addresses);
    }
}

pub(crate) struct ContentService(pub(crate) Arc<System>);

impl IContentService for ContentService {
    fn register_content_observer(
        &self,
        _: Caller,
        address: Option<Uri>,
        hears_of_parts: bool,
        callback: Option<Binder>,
        _: i32,
        _: i32,
    ) -> Result<()> {
        if let (Some(Uri(address)), Some(callback)) = (address, callback) {
            self.0.observers.0.lock().push(Observer {
                address,
                hears_of_parts,
                callback: IContentObserverProxy(callback),
            });
        }
        Ok(())
    }

    fn unregister_content_observer(&self, _: Caller, callback: Option<Binder>) -> Result<()> {
        let mut observers = self.0.observers.0.lock();
        observers.retain(|observer| Some(&observer.callback.0) != callback.as_ref());
        Ok(())
    }

    fn notify_change(
        &self,
        _: Caller,
        addresses: Vec<Uri>,
        by: Option<Binder>,
        hears_itself: bool,
        flags: i32,
        _: i32,
        _: i32,
        _: Option<String>,
    ) -> Result<()> {
        let except = by.as_ref().filter(|_| !hears_itself);
        self.0.observers.tell(&addresses, except, flags);
        self.0.jobs.content_changed(&addresses);
        Ok(())
    }

    fn get_master_sync_automatically(&self, _: Caller) -> Result<bool> {
        Ok(true)
    }
}
