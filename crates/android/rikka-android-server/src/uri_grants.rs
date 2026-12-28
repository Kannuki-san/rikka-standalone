use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rikka_android_binder::{Binder, Caller, Exception, Result};
use rikka_android_interfaces::android::app::IUriGrantsManager;
use rikka_android_types::{Intent, ParceledList, ProviderInfo, Uri, UriPermission};
use serde::{Deserialize, Serialize};

use crate::System;
use crate::observers::is_inside;
use crate::packages::ANY_USER_GRANT;

pub(crate) const READ: i32 = 1;
pub(crate) const WRITE: i32 = 1 << 1;
pub(crate) const PERSISTABLE: i32 = 1 << 6;
pub(crate) const PREFIX: i32 = 1 << 7;
const MODES: i32 = READ | WRITE;
const CONTENT: &str = "content";
const PERMISSION: &str = "android.content.UriPermission";

/// What one app lets another one do with something it offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Grant {
    address: String,
    /// Whether it holds for everything below the address too.
    is_prefix: bool,
    user: u32,
    modes: i32,
    /// What the app may keep beyond its own end, and what it has kept.
    keepable: i32,
    kept: i32,
    kept_at: i64,
}

/// What apps may do with things of others, by the addresses of these.
#[derive(Debug)]
pub(crate) struct UriGrants {
    file: PathBuf,
    grants: Vec<Grant>,
}

impl UriGrants {
    pub(crate) fn load(file: PathBuf) -> crate::Result<Self> {
        let grants = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        Ok(Self { file, grants })
    }

    fn save(&self) {
        let kept: Vec<_> = self.grants.iter().filter(|grant| grant.kept != 0).collect();
        let saved = serde_json::to_vec(&kept)
            .map_err(io::Error::other)
            .and_then(|bytes| rikka_fs::Replace::new(&self.file).write(bytes));
        if let Err(error) = saved {
            tracing::error!(%error, "failed to keep what apps may open");
        }
    }

    pub(crate) fn allows(&self, address: &str, user: u32, modes: i32) -> bool {
        let held = self.grants.iter().filter(|grant| {
            grant.user == user
                && (grant.address == address
                    || grant.is_prefix && is_inside(address, &grant.address))
        });
        held.fold(0, |held, grant| held | grant.modes) & modes == modes
    }

    pub(crate) fn add(&mut self, address: &str, user: u32, flags: i32) {
        let modes = flags & MODES;
        let is_prefix = flags & PREFIX != 0;
        let keepable = if flags & PERSISTABLE != 0 { modes } else { 0 };
        let known = self.grants.iter_mut().find(|grant| {
            grant.user == user && grant.address == address && grant.is_prefix == is_prefix
        });
        match known {
            Some(known) => {
                known.modes |= modes;
                known.keepable |= keepable;
            }
            None => self.grants.push(Grant {
                address: address.to_owned(),
                is_prefix,
                user,
                modes,
                keepable,
                kept: 0,
                kept_at: 0,
            }),
        }
    }

    /// Lets an app keep what it was given for good. Tells whether it may.
    fn keep(&mut self, address: &str, user: u32, modes: i32) -> bool {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |since| since.as_millis() as i64);
        let mut is_kept = false;
        for grant in &mut self.grants {
            if grant.user == user && grant.address == address && grant.keepable & modes == modes {
                grant.kept |= modes;
                grant.kept_at = now;
                is_kept = true;
            }
        }
        if is_kept {
            self.save();
        }
        is_kept
    }

    fn release(&mut self, address: &str, user: u32, modes: i32) {
        for grant in &mut self.grants {
            if grant.user == user && grant.address == address {
                grant.kept &= !modes;
            }
        }
        self.save();
    }

    /// Takes back what others were given, or only one of them.
    fn revoke(&mut self, address: &str, modes: i32, user: Option<u32>) {
        for grant in &mut self.grants {
            if user.is_none_or(|user| grant.user == user) && is_inside(&grant.address, address) {
                grant.modes &= !modes;
                grant.kept &= !modes;
                grant.keepable &= !modes;
            }
        }
        self.grants.retain(|grant| grant.modes != 0);
        self.save();
    }

    /// Forgets what an app was given only for as long as it runs.
    pub(crate) fn rest(&mut self, user: u32) {
        for grant in self.grants.iter_mut().filter(|grant| grant.user == user) {
            grant.modes = grant.kept;
        }
        self.grants.retain(|grant| grant.modes != 0);
    }

    pub(crate) fn forget_user(&mut self, user: u32) {
        self.grants.retain(|grant| grant.user != user);
        self.save();
    }

    fn listed(&self, is_meant: impl Fn(&Grant) -> bool) -> ParceledList {
        let meant = self.grants.iter().filter(|grant| is_meant(grant));
        let listed = meant.map(|grant| UriPermission {
            uri: Some(Uri(grant.address.clone())),
            modes: if grant.kept != 0 {
                grant.kept
            } else {
                grant.modes
            },
            kept_at: if grant.kept != 0 {
                grant.kept_at
            } else {
                i64::MIN
            },
        });
        ParceledList::new(PERMISSION, &listed.collect::<Vec<_>>())
    }
}

impl System {
    /// Whether an app may do something with what a provider offers, as its
    /// owner, by a permission, or because it was let.
    pub(crate) fn may_open(&self, address: &Uri, user: u32, modes: i32) -> bool {
        user <= ANY_USER_GRANT || self.uri_grants.lock().allows(&address.0, user, modes)
    }

    /// Whether an app may let others open something. The provider may be asked,
    /// so nobody who calls this holds the state.
    fn may_hand_on(self: &Arc<Self>, address: &Uri, user: u32, modes: i32) -> bool {
        let Some(authority) = address.authority() else {
            return false;
        };
        if self.may_open(address, user, modes) {
            return true;
        }
        let provider = self.packages.lock().provider(authority);
        let Some((app, info)) = provider.filter(|(_, info)| info.grants_uri_permissions) else {
            return false;
        };
        app.user() == user || self.may_use(&info, address, user, modes)
    }

    /// Whether an app has the permissions a provider asks for, which the
    /// provider itself has the last word on if it wants that.
    fn may_use(
        self: &Arc<Self>,
        info: &ProviderInfo,
        address: &Uri,
        user: u32,
        modes: i32,
    ) -> bool {
        let needed = [
            (READ, &info.read_permission),
            (WRITE, &info.write_permission),
        ];
        let mut needed = needed.into_iter().filter(|(mode, _)| modes & mode != 0);
        let has_all = needed.all(|(_, permission)| {
            let permission = permission.as_deref();
            permission.is_none_or(|permission| self.is_permitted(permission, user))
        });
        if !info.component.is_exported || !has_all {
            return false;
        }
        if !info.forces_uri_permissions {
            return true;
        }
        let allowed = self
            .remote(address)
            .map(|provider| provider.allows(address, user, modes));
        allowed.is_some_and(|allowed| allowed.unwrap_or(false))
    }

    /// Lets an app open something, if the one who lets it may do so.
    pub(crate) fn let_open(
        self: &Arc<Self>,
        from: u32,
        to: u32,
        address: &Uri,
        flags: i32,
    ) -> bool {
        if from == to || address.scheme() != Some(CONTENT) || flags & MODES == 0 {
            return true;
        }
        let may = self.may_hand_on(address, from, flags & MODES);
        match may {
            true => self.uri_grants.lock().add(&address.0, to, flags),
            false => tracing::debug!(
                address = address.0,
                from,
                to,
                "app cannot let others open it"
            ),
        }
        may
    }

    /// Lets an app open all that an intent hands to it.
    pub(crate) fn let_open_all(self: &Arc<Self>, from: u32, to: u32, intent: &Intent) {
        if intent.flags & MODES == 0 {
            return;
        }
        let handed = intent.clip.iter().flat_map(|clip| &clip.items);
        for address in handed
            .filter_map(|item| item.uri.as_ref())
            .chain(&intent.data)
        {
            self.let_open(from, to, address, intent.flags);
        }
        let nested = intent.clip.iter().flat_map(|clip| &clip.items);
        for intent in nested.filter_map(|item| item.intent.as_deref()) {
            self.let_open_all(from, to, intent);
        }
    }

    /// Takes back what was let.
    pub(crate) fn no_longer_let(
        self: &Arc<Self>,
        from: Caller,
        to: Option<&str>,
        address: &Uri,
        modes: i32,
    ) {
        if !self.may_hand_on(address, from.user, 0) {
            return;
        }
        let user = to.and_then(|to| self.packages.lock().get(to).map(|app| app.user()));
        if to.is_none() || user.is_some() {
            let modes = modes & MODES;
            self.uri_grants.lock().revoke(&address.0, modes, user);
        }
    }
}

pub(crate) struct UriGrantsManager(pub(crate) Arc<System>);

impl UriGrantsManager {
    fn user_of(&self, caller: Caller, package: Option<&str>) -> u32 {
        let packages = self.0.packages.lock();
        let named = package.and_then(|package| packages.get(package));
        match named {
            Some(app) if caller.user <= ANY_USER_GRANT => app.user(),
            _ => caller.user,
        }
    }
}

impl IUriGrantsManager for UriGrantsManager {
    fn take_persistable_uri_permission(
        &self,
        caller: Caller,
        address: Option<Uri>,
        modes: i32,
        package: Option<String>,
        _: i32,
    ) -> Result<()> {
        let user = self.user_of(caller, package.as_deref());
        let address = address.unwrap_or_default();
        let is_kept = self
            .0
            .uri_grants
            .lock()
            .keep(&address.0, user, modes & MODES);
        match is_kept {
            true => {
                self.0.documents.keep(&address);
                Ok(())
            }
            false => Err(rikka_android_binder::Error::exception(
                Exception::Security,
                format!("no persistable permission grants found for {}", address.0),
            )),
        }
    }

    fn release_persistable_uri_permission(
        &self,
        caller: Caller,
        address: Option<Uri>,
        modes: i32,
        package: Option<String>,
        _: i32,
    ) -> Result<()> {
        let user = self.user_of(caller, package.as_deref());
        let address = address.unwrap_or_default();
        self.0
            .uri_grants
            .lock()
            .release(&address.0, user, modes & MODES);
        Ok(())
    }

    fn grant_uri_permission_from_owner(
        &self,
        caller: Caller,
        _: Option<Binder>,
        _: i32,
        package: Option<String>,
        address: Option<Uri>,
        modes: i32,
        _: i32,
        _: i32,
    ) -> Result<()> {
        let (Some(package), Some(address)) = (package, address) else {
            return Ok(());
        };
        let to = self.0.packages.lock().get(&package).map(|app| app.user());
        if let Some(to) = to {
            self.0.let_open(caller.user, to, &address, modes);
        }
        Ok(())
    }

    fn get_granted_uri_permissions(
        &self,
        caller: Caller,
        package: Option<String>,
        _: i32,
    ) -> Result<Option<ParceledList>> {
        let user = self.user_of(caller, package.as_deref());
        let grants = self.0.uri_grants.lock();
        Ok(Some(grants.listed(|grant| grant.user == user)))
    }

    fn clear_granted_uri_permissions(
        &self,
        caller: Caller,
        package: Option<String>,
        _: i32,
    ) -> Result<()> {
        let user = self.user_of(caller, package.as_deref());
        self.0.uri_grants.lock().forget_user(user);
        Ok(())
    }

    fn get_uri_permissions(
        &self,
        caller: Caller,
        package: Option<String>,
        is_incoming: bool,
        is_kept: bool,
    ) -> Result<Option<ParceledList>> {
        let user = self.user_of(caller, package.as_deref());
        let grants = self.0.uri_grants.lock();
        let packages = self.0.packages.lock();
        let is_own = |grant: &Grant| {
            let address = Uri(grant.address.clone());
            let provider = address.authority().and_then(|name| packages.provider(name));
            provider.is_some_and(|(app, _)| app.user() == user)
        };
        Ok(Some(grants.listed(|grant| {
            let is_meant = match is_incoming {
                true => grant.user == user,
                false => is_own(grant),
            };
            is_meant && (!is_kept || grant.kept != 0)
        })))
    }

    fn check_grant_uri_permission_ignore_non_system(
        &self,
        _: Caller,
        _: i32,
        _: Option<String>,
        _: Option<Uri>,
        _: i32,
        _: i32,
    ) -> Result<i32> {
        const NOT_NEEDED: i32 = -1;
        Ok(NOT_NEEDED)
    }
}
