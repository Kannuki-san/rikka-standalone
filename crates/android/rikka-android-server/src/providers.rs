use std::sync::Arc;
use std::time::{Duration, Instant};

use rikka_android_binder::{Binder, Caller, Exception};
use rikka_android_content::serve;
use rikka_android_types::{ContentProviderHolder, ProviderInfo};

use crate::activities::Token;
use crate::documents::{self, DocumentsProvider};
use crate::media_store;
use crate::packages::NO_DETAILS;
use crate::settings::{self, SettingsProvider};
use crate::{Error, System};

const PROVIDER_WAIT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProviderUse {
    pub(crate) host: i32,
    pub(crate) user: i32,
}

impl System {
    pub(crate) fn provider_holder(
        self: &Arc<Self>,
        caller: Caller,
        authority: &str,
    ) -> Result<Option<ContentProviderHolder>, Error> {
        if let Some((info, provider)) = self.own_provider(authority) {
            return Ok(Some(holder(info, provider)));
        }
        let Some((_, info)) = self.packages.lock().provider(authority, NO_DETAILS) else {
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
            None => self.start_process(&mut state, &name, &info.component.application, user)?,
        };
        if process == caller.process {
            return Ok(Some(ContentProviderHolder {
                is_local: true,
                ..holder_without_provider(info)
            }));
        }
        let usage = ProviderUse {
            host: process,
            user: caller.process,
        };
        if !state.provider_uses.contains(&usage) {
            state.provider_uses.push(usage);
        }
        let until = Instant::now() + PROVIDER_WAIT;
        loop {
            let known = state.processes.get(process);
            let Some(known) = known else {
                return Ok(None);
            };
            if let Some(provider) = known.providers.get(authority) {
                return Ok(Some(holder(info, provider.clone())));
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                tracing::warn!(authority, "provider was not made in time");
                return Ok(None);
            }
            state = self.providers_changed.wait_timeout(state, left).0;
        }
    }

    pub(crate) fn own_provider(
        self: &Arc<Self>,
        authority: &str,
    ) -> Option<(ProviderInfo, Binder)> {
        let system = Arc::clone(self);
        let (provider, class) = match authority {
            settings::AUTHORITY => (
                serve(SettingsProvider(system)),
                "com.android.providers.settings.SettingsProvider",
            ),
            documents::AUTHORITY => (serve(DocumentsProvider(system)), "sh.rikka.Documents"),
            _ => return None,
        };
        let info = ProviderInfo {
            authority: Some(authority.to_owned()),
            ..self.provider_of_android(class)
        };
        Some((info, provider))
    }

    fn provider_of_android(&self, class: &str) -> ProviderInfo {
        let packages = self.packages.lock();
        let mut info = ProviderInfo::default();
        if let Some(android) = packages.get(crate::packages::ANDROID) {
            info.component.application = android.application.clone();
        }
        let package = class
            .rsplit_once('.')
            .map(|(package, _)| package.to_owned());
        info.component.item.package_name = package;
        info.component.item.name = Some(class.to_owned());
        info.grants_uri_permissions = true;
        info.component.is_enabled = true;
        info.component.is_exported = true;
        info
    }

    pub(crate) fn publish_providers(
        self: &Arc<Self>,
        number: i32,
        providers: Vec<ContentProviderHolder>,
    ) {
        let mut state = self.state.lock();
        let Some(process) = state.processes.get_mut(number) else {
            return;
        };
        for holder in providers {
            let (Some(authorities), Some(provider)) = (holder.info.authority, holder.provider)
            else {
                continue;
            };
            for authority in authorities.split(';') {
                process
                    .providers
                    .insert(authority.to_owned(), provider.clone());
            }
        }
        let media = process.providers.get(media_store::AUTHORITY).cloned();
        self.providers_changed.notify_all();
        drop(state);
        let is_new = self
            .media
            .lock()
            .as_ref()
            .is_none_or(|media| media.process != number);
        if let Some(media) = media.filter(|_| is_new) {
            self.media_began(number, media);
        }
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
