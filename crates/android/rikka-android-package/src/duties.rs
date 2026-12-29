use rikka_android_types::{AuthenticatorDescription, ServiceInfo, SyncAdapterType};

use crate::attributes as attr;
use crate::manifest::Reading;
use crate::{Declared, Document, Element, Manifest, Resources, Result, Selection, Value};

const AUTHENTICATOR: &str = "android.accounts.AccountAuthenticator";
const SYNC_ADAPTER: &str = "android.content.SyncAdapter";

/// What a service of an app does for all others.
#[derive(Clone, Debug)]
pub enum Work {
    /// Looks after accounts.
    Authenticator(AuthenticatorDescription),
    /// Keeps something in step with an account.
    SyncAdapter(SyncAdapterType),
}

/// A service with something it does for all apps.
#[derive(Clone, Debug)]
pub struct Duty {
    /// The class of the service.
    pub class: String,
    pub work: Work,
}

fn is_doing(service: &Declared<ServiceInfo>, action: &str) -> bool {
    let mut actions = service.filters.iter().flat_map(|filter| &filter.actions);
    actions.any(|known| known.as_deref() == Some(action))
}

pub(crate) fn duties(
    manifest: &Manifest,
    resources: &Resources,
    selection: &Selection,
    mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>>,
) -> Result<Vec<Duty>> {
    let reading = Reading {
        resources,
        selection,
        package: manifest.package.clone(),
        target_sdk: manifest.application.target_sdk,
    };
    let mut duties = Vec::new();
    for service in &manifest.services {
        let item = &service.info.component.item;
        for action in [AUTHENTICATOR, SYNC_ADAPTER] {
            let described = item.meta_data.as_ref().and_then(|data| data.int(action));
            let (Some(described), Some(class)) = (described, &item.name) else {
                continue;
            };
            let Some(Value::Text(path)) = resources.get(described as u32, selection) else {
                continue;
            };
            let bytes = match is_doing(service, action) {
                true => read(path)?,
                false => None,
            };
            let Some(bytes) = bytes else {
                continue;
            };
            let root = Document::read(&bytes)?.root;
            let work = match action {
                AUTHENTICATOR => Work::Authenticator(reading.authenticator(&root)),
                _ => Work::SyncAdapter(reading.sync_adapter(&root)),
            };
            let class = class.clone();
            duties.push(Duty { class, work });
        }
    }
    Ok(duties)
}

impl Reading<'_> {
    fn authenticator(&self, element: &Element) -> AuthenticatorDescription {
        AuthenticatorDescription {
            kind: self.text(element, attr::ACCOUNT_TYPE),
            package: Some(self.package.clone()),
            label: self.reference(element, attr::LABEL),
            icon: self.reference(element, attr::ICON),
            small_icon: self.reference(element, attr::SMALL_ICON),
            preferences: self.reference(element, attr::ACCOUNT_PREFERENCES),
            has_own_tokens: self.is(element, attr::CUSTOM_TOKENS, false),
        }
    }

    fn sync_adapter(&self, element: &Element) -> SyncAdapterType {
        SyncAdapterType {
            authority: self.text(element, attr::CONTENT_AUTHORITY),
            account_kind: self.text(element, attr::ACCOUNT_TYPE),
            is_visible: self.is(element, attr::USER_VISIBLE, true),
            uploads: self.is(element, attr::SUPPORTS_UPLOADING, true),
            is_always_syncable: self.is(element, attr::IS_ALWAYS_SYNCABLE, false),
            allows_parallel: self.is(element, attr::ALLOW_PARALLEL_SYNCS, false),
            settings: self.text(element, attr::SETTINGS_ACTIVITY),
            package: Some(self.package.clone()),
        }
    }
}
