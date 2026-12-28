use std::sync::Arc;
use std::time::Duration;

use rikka_android_binder::{Binder, Caller, Exception};
use rikka_android_types::{ContentProviderHolder, ProviderInfo};
use rikka_sync::Condvar;

use crate::activities::Token;
use crate::{Error, System, settings};

const PROVIDER_WAIT: Duration = Duration::from_secs(20);

/// An app that waits for a provider to be made.
#[derive(Debug)]
pub(crate) struct ProviderWait {
    authority: String,
    changed: Arc<Condvar>,
}

/// A process that uses what a provider in another one has.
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
        if authority == settings::AUTHORITY {
            let info = ProviderInfo {
                authority: Some(authority.to_owned()),
                ..self.provider_of_android()
            };
            return Ok(Some(holder(
                info,
                Binder::new(settings::SettingsProvider(Arc::clone(self))),
            )));
        }
        let Some((_, info)) = self.packages.lock().provider(authority) else {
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
            None => self.start_process(&mut state, &name, &info.component.application)?,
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
        let changed = Arc::new(Condvar::new());
        state.provider_waits.push(ProviderWait {
            authority: authority.to_owned(),
            changed: Arc::clone(&changed),
        });
        loop {
            let known = state.processes.get(process);
            let Some(known) = known else {
                return Ok(None);
            };
            if let Some(provider) = known.providers.get(authority) {
                return Ok(Some(holder(info, provider.clone())));
            }
            let (next, is_late) = changed.wait_timeout(state, PROVIDER_WAIT);
            state = next;
            if is_late.timed_out() {
                tracing::warn!(authority, "provider was not made in time");
                return Ok(None);
            }
        }
    }

    fn provider_of_android(&self) -> ProviderInfo {
        let packages = self.packages.lock();
        let mut info = ProviderInfo::default();
        if let Some(android) = packages.get(crate::packages::ANDROID) {
            info.component.application = android.application.clone();
        }
        info.component.item.package_name = Some("com.android.providers.settings".to_owned());
        info.component.item.name =
            Some("com.android.providers.settings.SettingsProvider".to_owned());
        info.component.is_enabled = true;
        info.component.is_exported = true;
        info
    }

    /// Keeps the providers a process has made, for those who wait for them.
    pub(crate) fn publish_providers(&self, process: i32, providers: Vec<ContentProviderHolder>) {
        let mut state = self.state.lock();
        let Some(process) = state.processes.get_mut(process) else {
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
        let known: Vec<_> = process.providers.keys().cloned().collect();
        state.provider_waits.retain(|wait| {
            let is_there = known.contains(&wait.authority);
            if is_there {
                wait.changed.notify_all();
            }
            !is_there
        });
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
