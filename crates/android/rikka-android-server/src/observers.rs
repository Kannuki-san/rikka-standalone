use std::collections::BTreeSet;
use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Result};
use rikka_android_interfaces::android::content::IContentService;
use rikka_android_interfaces::android::database::IContentObserverProxy;
use rikka_android_types::{
    Account, Bundle, ComponentName, PeriodicSync, SyncAdapterType, SyncInfo, SyncRequest, Uri,
};
use rikka_sync::Mutex;

use crate::System;

const ME: i32 = 0;
const SYNCS_TO_NETWORK: i32 = 1;

#[derive(Clone, Debug)]
struct Observer {
    process: i32,
    address: String,
    hears_of_parts: bool,
    callback: IContentObserverProxy,
}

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
    pub(crate) fn forget_process(&self, process: i32) {
        self.0.lock().retain(|observer| observer.process != process);
    }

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
        caller: Caller,
        address: Option<Uri>,
        hears_of_parts: bool,
        callback: Option<Binder>,
        _: i32,
        _: i32,
    ) -> Result<()> {
        if let (Some(Uri(address)), Some(callback)) = (address, callback) {
            self.0.observers.0.lock().push(Observer {
                process: caller.process,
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
        if flags & SYNCS_TO_NETWORK != 0 {
            let authorities: BTreeSet<_> = addresses.iter().filter_map(Uri::authority).collect();
            for authority in authorities {
                self.0.sync_local_change(authority);
            }
        }
        Ok(())
    }

    fn request_sync(
        &self,
        _: Caller,
        account: Option<Account>,
        authority: Option<String>,
        extras: Option<Bundle>,
        _: Option<String>,
    ) -> Result<()> {
        let extras = extras.unwrap_or_default();
        self.0
            .request_sync(account.as_ref(), authority.as_deref(), &extras);
        Ok(())
    }

    fn sync(&self, _: Caller, request: Option<SyncRequest>, _: Option<String>) -> Result<()> {
        let Some(request) = request else {
            return Ok(());
        };
        let extras = request.extras.unwrap_or_default();
        match (request.is_periodic, &request.account, &request.authority) {
            (true, Some(account), Some(authority)) => {
                self.0
                    .sync_again_and_again(account, authority, &extras, request.period);
            }
            (_, account, authority) => {
                self.0
                    .request_sync(account.as_ref(), authority.as_deref(), &extras);
            }
        }
        Ok(())
    }

    fn cancel_sync(
        &self,
        _: Caller,
        account: Option<Account>,
        authority: Option<String>,
        _: Option<ComponentName>,
    ) -> Result<()> {
        self.0.cancel_syncs(account.as_ref(), authority.as_deref());
        Ok(())
    }

    fn cancel_request(&self, caller: Caller, request: Option<SyncRequest>) -> Result<()> {
        let Some(request) = request else {
            return Ok(());
        };
        if request.is_periodic {
            let (account, authority) = (request.account.clone(), request.authority.clone());
            self.remove_periodic_sync(caller, account, authority, request.extras)?;
        }
        self.0
            .cancel_syncs(request.account.as_ref(), request.authority.as_deref());
        Ok(())
    }

    fn get_sync_automatically(
        &self,
        _: Caller,
        account: Option<Account>,
        authority: Option<String>,
    ) -> Result<bool> {
        let wanted = account.zip(authority);
        Ok(wanted.is_some_and(|(account, authority)| {
            self.0.is_synced_automatically(&account, &authority)
        }))
    }

    fn set_sync_automatically(
        &self,
        _: Caller,
        account: Option<Account>,
        authority: Option<String>,
        is_automatic: bool,
    ) -> Result<()> {
        if let (Some(account), Some(authority)) = (account, authority) {
            self.0
                .sync_automatically(&account, &authority, is_automatic);
        }
        Ok(())
    }

    fn get_periodic_syncs(
        &self,
        _: Caller,
        account: Option<Account>,
        authority: Option<String>,
        _: Option<ComponentName>,
    ) -> Result<Vec<PeriodicSync>> {
        let wanted = account.zip(authority);
        Ok(wanted.map_or_else(Vec::new, |(account, authority)| {
            self.0.periodic_syncs(&account, &authority)
        }))
    }

    fn add_periodic_sync(
        &self,
        _: Caller,
        account: Option<Account>,
        authority: Option<String>,
        extras: Option<Bundle>,
        seconds: i64,
    ) -> Result<()> {
        if let (Some(account), Some(authority)) = (account, authority) {
            let extras = extras.unwrap_or_default();
            self.0
                .sync_again_and_again(&account, &authority, &extras, seconds);
        }
        Ok(())
    }

    fn remove_periodic_sync(
        &self,
        _: Caller,
        account: Option<Account>,
        authority: Option<String>,
        extras: Option<Bundle>,
    ) -> Result<()> {
        if let (Some(account), Some(authority)) = (account, authority) {
            let extras = extras.unwrap_or_default();
            self.0.no_longer_sync(&account, &authority, &extras);
        }
        Ok(())
    }

    fn get_is_syncable(
        &self,
        _: Caller,
        account: Option<Account>,
        authority: Option<String>,
    ) -> Result<i32> {
        const UNKNOWN: i32 = -1;
        let wanted = account.zip(authority);
        Ok(wanted.map_or(UNKNOWN, |(account, authority)| {
            self.0.syncable(&account, &authority)
        }))
    }

    fn set_is_syncable(
        &self,
        _: Caller,
        account: Option<Account>,
        authority: Option<String>,
        chosen: i32,
    ) -> Result<()> {
        if let (Some(account), Some(authority)) = (account, authority) {
            self.0.let_sync(&account, &authority, chosen);
        }
        Ok(())
    }

    fn set_master_sync_automatically(&self, _: Caller, is_on: bool) -> Result<()> {
        self.0.turn_syncs(is_on);
        Ok(())
    }

    fn get_master_sync_automatically(&self, _: Caller) -> Result<bool> {
        Ok(self.0.are_syncs_on())
    }

    fn get_current_syncs(&self, _: Caller) -> Result<Vec<SyncInfo>> {
        Ok(self.0.current_syncs())
    }

    fn get_sync_adapter_types(&self, _: Caller) -> Result<Vec<SyncAdapterType>> {
        let adapters = self.0.sync_adapters().into_iter();
        Ok(adapters.map(|(_, adapter)| adapter).collect())
    }

    fn is_sync_active(
        &self,
        _: Caller,
        account: Option<Account>,
        authority: Option<String>,
        _: Option<ComponentName>,
    ) -> Result<bool> {
        let running = self.0.current_syncs();
        Ok(running
            .iter()
            .any(|sync| sync.account == account && sync.authority == authority))
    }

    fn is_sync_pending(
        &self,
        _: Caller,
        account: Option<Account>,
        authority: Option<String>,
        _: Option<ComponentName>,
    ) -> Result<bool> {
        let wanted = account.zip(authority);
        Ok(wanted.is_some_and(|(account, authority)| self.0.is_sync_waiting(&account, &authority)))
    }

    fn add_status_change_listener(
        &self,
        caller: Caller,
        mask: i32,
        observer: Option<Binder>,
    ) -> Result<()> {
        if let Some(observer) = observer {
            self.0.watch_syncs(caller.process, mask, observer);
        }
        Ok(())
    }

    fn remove_status_change_listener(&self, _: Caller, observer: Option<Binder>) -> Result<()> {
        if let Some(observer) = observer {
            self.0.no_longer_watch_syncs(&observer);
        }
        Ok(())
    }

    fn sync_as_user(
        &self,
        caller: Caller,
        request: Option<SyncRequest>,
        _: i32,
        package: Option<String>,
    ) -> Result<()> {
        self.sync(caller, request, package)
    }

    fn cancel_sync_as_user(
        &self,
        caller: Caller,
        account: Option<Account>,
        authority: Option<String>,
        service: Option<ComponentName>,
        _: i32,
    ) -> Result<()> {
        self.cancel_sync(caller, account, authority, service)
    }

    fn get_sync_automatically_as_user(
        &self,
        caller: Caller,
        account: Option<Account>,
        authority: Option<String>,
        _: i32,
    ) -> Result<bool> {
        self.get_sync_automatically(caller, account, authority)
    }

    fn set_sync_automatically_as_user(
        &self,
        caller: Caller,
        account: Option<Account>,
        authority: Option<String>,
        is_automatic: bool,
        _: i32,
    ) -> Result<()> {
        self.set_sync_automatically(caller, account, authority, is_automatic)
    }

    fn get_is_syncable_as_user(
        &self,
        caller: Caller,
        account: Option<Account>,
        authority: Option<String>,
        _: i32,
    ) -> Result<i32> {
        self.get_is_syncable(caller, account, authority)
    }

    fn set_is_syncable_as_user(
        &self,
        caller: Caller,
        account: Option<Account>,
        authority: Option<String>,
        chosen: i32,
        _: i32,
    ) -> Result<()> {
        self.set_is_syncable(caller, account, authority, chosen)
    }

    fn set_master_sync_automatically_as_user(
        &self,
        caller: Caller,
        is_on: bool,
        _: i32,
    ) -> Result<()> {
        self.set_master_sync_automatically(caller, is_on)
    }

    fn get_master_sync_automatically_as_user(&self, caller: Caller, _: i32) -> Result<bool> {
        self.get_master_sync_automatically(caller)
    }

    fn get_current_syncs_as_user(&self, caller: Caller, _: i32) -> Result<Vec<SyncInfo>> {
        self.get_current_syncs(caller)
    }

    fn get_sync_adapter_types_as_user(
        &self,
        caller: Caller,
        _: i32,
    ) -> Result<Vec<SyncAdapterType>> {
        self.get_sync_adapter_types(caller)
    }

    fn is_sync_pending_as_user(
        &self,
        caller: Caller,
        account: Option<Account>,
        authority: Option<String>,
        service: Option<ComponentName>,
        _: i32,
    ) -> Result<bool> {
        self.is_sync_pending(caller, account, authority, service)
    }
}
