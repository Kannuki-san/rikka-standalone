use std::sync::Arc;

use rikka_android_binder::{
    Binder, Caller, CharSequence, Error, Exception, Reader, Result, Writer,
};
use rikka_android_interfaces::android::content::pm::{IPackageInstallerServer, IPackageManager};
use rikka_android_types::{
    ActivityInfo, Answer, ApplicationInfo, ComponentInfo, ComponentName, FeatureInfo, Intent,
    IntentFilter, PackageInfo, ParceledList, ProviderInfo, ResolveInfo, ServiceInfo,
};

use sha2::{Digest as _, Sha256};

use crate::System;
use crate::activity_task_manager::into_exception;
use crate::documents;
use crate::installer::{INSTALLS, Installer};
use crate::packages::{Installed, NO_DETAILS};
use crate::system::FEATURES;

const DEFAULT_ONLY: i64 = 1 << 16;
const GRANTED: i32 = 0;
const DENIED: i32 = -1;
const SAME_SIGNERS: i32 = 0;
const OTHER_SIGNERS: i32 = -3;
const GLES: i32 = 0x0003_0002;
const PACKAGE_INFO: &str = "android.content.pm.PackageInfo";
const PERMISSION_CONTROLLER: &str = "com.android.permissioncontroller";
const RESOLVE_INFO: &str = "android.content.pm.ResolveInfo";

struct Found {
    app: Arc<Installed>,
    answer: Answer,
    filter: Option<IntentFilter>,
    quality: i32,
}

impl Found {
    fn into_info(self) -> ResolveInfo {
        let item = match &self.answer {
            Answer::Activity(info) => &info.component.item,
            Answer::Service(info) => &info.component.item,
            Answer::Provider(info) => &info.component.item,
        };
        let filter = self.filter.as_ref();
        ResolveInfo {
            priority: filter.map_or(0, |filter| filter.priority),
            match_quality: self.quality,
            specific_index: -1,
            label: item.label,
            label_text: item.label_text.clone(),
            icon: item.icon,
            icon_resource: item.icon,
            target_user: -2,
            is_system: self.app.is_system(),
            filter: self.filter,
            component: Some(self.answer),
            ..ResolveInfo::default()
        }
    }
}

fn is_named(component: &ComponentInfo, name: &ComponentName) -> bool {
    component.item.name.as_ref() == Some(&name.class)
}

impl System {
    fn find<T: Clone>(
        &self,
        intent: &Intent,
        mime_type: Option<&str>,
        needs_default: bool,
        parts: impl Fn(&Installed) -> &[rikka_android_package::Declared<T>],
        component: impl Fn(&T) -> &ComponentInfo,
        answer: impl Fn(&Installed, &T) -> Answer,
    ) -> Vec<Found> {
        let intent = intent.selector.as_deref().unwrap_or(intent);
        let packages = self.packages.lock();
        let mut found = Vec::new();
        for app in packages.all() {
            let is_meant = match (&intent.component, &intent.package) {
                (Some(name), _) => name.package == app.name(),
                (None, Some(package)) => package == app.name(),
                (None, None) => true,
            };
            if !is_meant || !app.application.is_enabled {
                continue;
            }
            for part in parts(app)
                .iter()
                .filter(|part| app.is_enabled(component(&part.info)))
            {
                let best = match &intent.component {
                    Some(name) if is_named(component(&part.info), name) => Some((None, 0)),
                    Some(_) => None,
                    None => part
                        .filters
                        .iter()
                        .filter_map(|filter| {
                            let quality = filter.quality(intent, mime_type, needs_default)?;
                            Some((Some(filter.clone()), quality))
                        })
                        .max_by_key(|(filter, quality)| {
                            (
                                filter.as_ref().map_or(0, |filter| filter.priority),
                                *quality,
                            )
                        }),
                };
                if let Some((filter, quality)) = best {
                    found.push(Found {
                        app: Arc::clone(app),
                        answer: answer(app, &part.info),
                        filter,
                        quality,
                    });
                }
            }
        }
        found.sort_by_key(|found| {
            let priority = found.filter.as_ref().map_or(0, |filter| filter.priority);
            std::cmp::Reverse((priority, found.quality))
        });
        found
    }

    fn activities(
        &self,
        intent: &Intent,
        mime_type: Option<&str>,
        needs_default: bool,
        flags: i64,
    ) -> Vec<Found> {
        self.find(
            intent,
            mime_type,
            needs_default,
            |app| &app.manifest.activities,
            |info: &ActivityInfo| &info.component,
            |app, info| Answer::Activity(Box::new(app.activity(info, flags))),
        )
    }

    pub(crate) fn activities_for(
        &self,
        intent: &Intent,
        mime_type: Option<&str>,
    ) -> Vec<ActivityInfo> {
        let needs_default = intent.component.is_none();
        let found = self
            .activities(intent, mime_type, needs_default, NO_DETAILS)
            .into_iter();
        found
            .filter_map(|found| match found.answer {
                Answer::Activity(info) => Some(*info),
                _ => None,
            })
            .collect()
    }

    fn receivers(&self, intent: &Intent, mime_type: Option<&str>, flags: i64) -> Vec<Found> {
        self.find(
            intent,
            mime_type,
            false,
            |app| &app.manifest.receivers,
            |info: &ActivityInfo| &info.component,
            |app, info| Answer::Activity(Box::new(app.activity(info, flags))),
        )
    }

    fn services(&self, intent: &Intent, mime_type: Option<&str>, flags: i64) -> Vec<Found> {
        self.find(
            intent,
            mime_type,
            false,
            |app| &app.manifest.services,
            |info: &ServiceInfo| &info.component,
            |app, info| Answer::Service(app.service(info, flags)),
        )
    }

    pub(crate) fn resolve_service(
        &self,
        intent: &Intent,
        mime_type: Option<&str>,
    ) -> Option<ServiceInfo> {
        match self
            .services(intent, mime_type, NO_DETAILS)
            .into_iter()
            .next()?
            .answer
        {
            Answer::Service(info) => Some(info),
            _ => None,
        }
    }

    pub(crate) fn query_receivers(
        &self,
        intent: &Intent,
        mime_type: Option<&str>,
    ) -> Vec<ActivityInfo> {
        let found = self.receivers(intent, mime_type, NO_DETAILS).into_iter();
        found
            .filter_map(|found| match found.answer {
                Answer::Activity(info) => Some(*info),
                _ => None,
            })
            .collect()
    }
}

pub(crate) struct PackageManager(pub(crate) Arc<System>);

impl PackageManager {
    fn app(&self, name: Option<&str>) -> Option<Arc<Installed>> {
        self.0.packages.lock().get(name?).cloned()
    }

    fn part<T>(
        &self,
        name: Option<ComponentName>,
        read: impl FnOnce(&Installed, &ComponentName) -> Option<T>,
    ) -> Option<T> {
        let name = name?;
        let app = self.app(Some(&name.package))?;
        read(&app, &name)
    }
}

fn list(found: Vec<Found>) -> Option<ParceledList> {
    let infos: Vec<_> = found.into_iter().map(Found::into_info).collect();
    Some(ParceledList::new(RESOLVE_INFO, &infos))
}

fn is_signed_by(app: &Installed, certificate: Option<&[u8]>, kind: i32) -> bool {
    const AS_SHA256: i32 = 1;
    let shown = app.shown_certificates();
    let mut shown = shown.iter();
    certificate.is_some_and(|wanted| {
        shown.any(|shown| match kind {
            AS_SHA256 => Sha256::digest(shown).as_slice() == wanted,
            _ => shown == wanted,
        })
    })
}

impl IPackageManager for PackageManager {
    fn is_package_available(&self, _: Caller, name: Option<String>, _: i32) -> Result<bool> {
        Ok(self.app(name.as_deref()).is_some())
    }

    fn get_package_info(
        &self,
        _: Caller,
        name: Option<String>,
        flags: i64,
        _: i32,
    ) -> Result<Option<PackageInfo>> {
        Ok(self.app(name.as_deref()).map(|app| app.package_info(flags)))
    }

    fn get_package_uid(&self, _: Caller, name: Option<String>, _: i64, _: i32) -> Result<i32> {
        Ok(self
            .app(name.as_deref())
            .map_or(-1, |app| app.user() as i32))
    }

    fn get_application_info(
        &self,
        _: Caller,
        name: Option<String>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ApplicationInfo>> {
        Ok(self.app(name.as_deref()).map(|app| app.application(flags)))
    }

    fn get_target_sdk_version(&self, _: Caller, name: Option<String>) -> Result<i32> {
        Ok(self
            .app(name.as_deref())
            .map_or(-1, |app| app.application.target_sdk))
    }

    fn get_activity_info(
        &self,
        _: Caller,
        name: Option<ComponentName>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ActivityInfo>> {
        Ok(self.part(name, |app, name| {
            let mut all = app.manifest.activities.iter();
            let found = all.find(|part| is_named(&part.info.component, name))?;
            Some(app.activity(&found.info, flags))
        }))
    }

    fn get_receiver_info(
        &self,
        _: Caller,
        name: Option<ComponentName>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ActivityInfo>> {
        Ok(self.part(name, |app, name| {
            let mut all = app.manifest.receivers.iter();
            let found = all.find(|part| is_named(&part.info.component, name))?;
            Some(app.activity(&found.info, flags))
        }))
    }

    fn get_service_info(
        &self,
        _: Caller,
        name: Option<ComponentName>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ServiceInfo>> {
        Ok(self.part(name, |app, name| {
            let mut all = app.manifest.services.iter();
            let found = all.find(|part| is_named(&part.info.component, name))?;
            Some(app.service(&found.info, flags))
        }))
    }

    fn get_provider_info(
        &self,
        _: Caller,
        name: Option<ComponentName>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ProviderInfo>> {
        Ok(self.part(name, |app, name| {
            let mut all = app.manifest.providers.iter();
            let found = all.find(|part| is_named(&part.info.component, name))?;
            Some(app.provider(&found.info, flags))
        }))
    }

    fn resolve_intent(
        &self,
        _: Caller,
        intent: Option<Intent>,
        mime_type: Option<String>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ResolveInfo>> {
        let Some(intent) = intent else {
            return Ok(None);
        };
        let found = self.0.activities(
            &intent,
            mime_type.as_deref(),
            flags & DEFAULT_ONLY != 0,
            flags,
        );
        Ok(found.into_iter().next().map(Found::into_info))
    }

    fn query_intent_activities(
        &self,
        _: Caller,
        intent: Option<Intent>,
        mime_type: Option<String>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ParceledList>> {
        let needs_default = flags & DEFAULT_ONLY != 0;
        let found = intent.map(|intent| {
            self.0
                .activities(&intent, mime_type.as_deref(), needs_default, flags)
        });
        Ok(list(found.unwrap_or_default()))
    }

    fn query_intent_receivers(
        &self,
        _: Caller,
        intent: Option<Intent>,
        mime_type: Option<String>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ParceledList>> {
        let found = intent.map(|intent| self.0.receivers(&intent, mime_type.as_deref(), flags));
        Ok(list(found.unwrap_or_default()))
    }

    fn query_intent_services(
        &self,
        _: Caller,
        intent: Option<Intent>,
        mime_type: Option<String>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ParceledList>> {
        let found = intent.map(|intent| self.0.services(&intent, mime_type.as_deref(), flags));
        Ok(list(found.unwrap_or_default()))
    }

    fn query_intent_content_providers(
        &self,
        _: Caller,
        intent: Option<Intent>,
        mime_type: Option<String>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ParceledList>> {
        const OFFERS_DOCUMENTS: &str = "android.content.action.DOCUMENTS_PROVIDER";
        let Some(intent) = intent else {
            return Ok(Some(ParceledList::empty()));
        };
        let found = self.0.find(
            &intent,
            mime_type.as_deref(),
            false,
            |app| &app.manifest.providers,
            |info: &ProviderInfo| &info.component,
            |app, info| Answer::Provider(app.provider(info, flags)),
        );
        let mut found: Vec<_> = found.into_iter().map(Found::into_info).collect();
        if intent.action.as_deref() == Some(OFFERS_DOCUMENTS) {
            let own = self.0.own_provider(documents::AUTHORITY);
            found.extend(own.map(|(info, _)| ResolveInfo {
                component: Some(Answer::Provider(info)),
                ..ResolveInfo::default()
            }));
        }
        Ok(Some(ParceledList::new(RESOLVE_INFO, &found)))
    }

    fn resolve_service(
        &self,
        _: Caller,
        intent: Option<Intent>,
        mime_type: Option<String>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ResolveInfo>> {
        let found = intent.map(|intent| self.0.services(&intent, mime_type.as_deref(), flags));
        Ok(found
            .unwrap_or_default()
            .into_iter()
            .next()
            .map(Found::into_info))
    }

    fn resolve_content_provider(
        &self,
        _: Caller,
        authority: Option<String>,
        flags: i64,
        _: i32,
    ) -> Result<Option<ProviderInfo>> {
        let own = authority
            .as_deref()
            .and_then(|name| self.0.own_provider(name));
        if let Some((info, _)) = own {
            return Ok(Some(info));
        }
        let packages = self.0.packages.lock();
        let found = authority.and_then(|authority| packages.provider(&authority, flags));
        Ok(found.map(|(_, info)| info))
    }

    fn get_installed_applications(
        &self,
        _: Caller,
        flags: i64,
        _: i32,
    ) -> Result<Option<ParceledList>> {
        let packages = self.0.packages.lock();
        let infos: Vec<_> = packages.all().map(|app| app.application(flags)).collect();
        Ok(Some(ParceledList::new(
            "android.content.pm.ApplicationInfo",
            &infos,
        )))
    }

    fn check_permission(
        &self,
        _: Caller,
        permission: Option<String>,
        name: Option<String>,
        _: i32,
    ) -> Result<i32> {
        let app = self.app(name.as_deref());
        let is_granted = app
            .zip(permission)
            .is_some_and(|(app, permission)| app.is_granted(&permission));
        Ok(if is_granted { GRANTED } else { DENIED })
    }

    fn check_uid_permission(
        &self,
        _: Caller,
        permission: Option<String>,
        user: i32,
    ) -> Result<i32> {
        let is_granted =
            permission.is_some_and(|permission| self.0.is_permitted(&permission, user as u32));
        Ok(if is_granted { GRANTED } else { DENIED })
    }

    fn check_signatures(
        &self,
        _: Caller,
        one: Option<String>,
        other: Option<String>,
        _: i32,
    ) -> Result<i32> {
        let [one, other] = [one, other].map(|name| self.app(name.as_deref()));
        let is_same = one
            .zip(other)
            .is_some_and(|(one, other)| one.has_signer_of(&other));
        Ok(if is_same { SAME_SIGNERS } else { OTHER_SIGNERS })
    }

    fn has_signing_certificate(
        &self,
        _: Caller,
        name: Option<String>,
        certificate: Option<Vec<u8>>,
        kind: i32,
    ) -> Result<bool> {
        let app = self.app(name.as_deref());
        Ok(app.is_some_and(|app| is_signed_by(&app, certificate.as_deref(), kind)))
    }

    fn has_uid_signing_certificate(
        &self,
        _: Caller,
        user: i32,
        certificate: Option<Vec<u8>>,
        kind: i32,
    ) -> Result<bool> {
        let packages = self.0.packages.lock();
        let mut apps = packages.of_user(user as u32);
        Ok(apps.any(|app| is_signed_by(app, certificate.as_deref(), kind)))
    }

    fn get_packages_for_uid(&self, _: Caller, user: i32) -> Result<Vec<String>> {
        let packages = self.0.packages.lock();
        Ok(packages
            .of_user(user as u32)
            .map(|app| app.name().to_owned())
            .collect())
    }

    fn get_name_for_uid(&self, _: Caller, user: i32) -> Result<Option<String>> {
        let packages = self.0.packages.lock();
        let mut of_user = packages.of_user(user as u32);
        Ok(of_user.next().map(|app| app.name().to_owned()))
    }

    fn has_system_feature(&self, _: Caller, name: Option<String>, version: i32) -> Result<bool> {
        tracing::trace!(?name, version, "app asks for feature");
        Ok(FEATURES.iter().any(|(known, known_version)| {
            Some(*known) == name.as_deref() && *known_version >= version
        }))
    }

    fn get_system_available_features(&self, _: Caller) -> Result<Option<ParceledList>> {
        let mut features: Vec<_> = FEATURES
            .iter()
            .map(|(name, version)| FeatureInfo {
                name: Some((*name).to_owned()),
                version: *version,
                ..FeatureInfo::default()
            })
            .collect();
        features.push(FeatureInfo {
            required_gles_version: GLES,
            ..FeatureInfo::default()
        });
        Ok(Some(ParceledList::new(
            "android.content.pm.FeatureInfo",
            &features,
        )))
    }

    fn get_system_shared_library_names(&self, _: Caller) -> Result<Vec<String>> {
        const LIBRARIES: [&str; 4] = [
            "android.test.base",
            "android.test.mock",
            "android.test.runner",
            "org.apache.http.legacy",
        ];
        Ok(LIBRARIES.map(str::to_owned).to_vec())
    }

    fn get_component_enabled_setting(
        &self,
        _: Caller,
        name: Option<ComponentName>,
        _: i32,
    ) -> Result<i32> {
        let setting = self.part(name, |app, name| Some(app.setting(&name.class)));
        Ok(setting.unwrap_or(0))
    }

    fn set_component_enabled_setting(
        &self,
        caller: Caller,
        name: Option<ComponentName>,
        setting: i32,
        _: i32,
        _: i32,
        _: Option<String>,
    ) -> Result<()> {
        let app = name.as_ref().and_then(|name| self.app(Some(&name.package)));
        let is_own = app.is_some_and(|app| app.user() == caller.user);
        let Some(name) = name.filter(|_| is_own) else {
            return Err(Error::exception(
                Exception::Security,
                "not a part of the app",
            ));
        };
        let mut packages = self.0.packages.lock();
        let changed = packages.enable(&name.package, &name.class, setting);
        drop(packages);
        if changed.map_err(into_exception)? {
            self.0.apps_changed();
        }
        Ok(())
    }

    fn get_installed_packages(
        &self,
        _: Caller,
        flags: i64,
        _: i32,
    ) -> Result<Option<ParceledList>> {
        let packages = self.0.packages.lock();
        let all = packages.all().map(|app| app.package_info(flags));
        Ok(Some(ParceledList::numbering_values(PACKAGE_INFO, all)))
    }

    fn get_permission_controller_package_name(&self, _: Caller) -> Result<Option<String>> {
        Ok(Some(PERMISSION_CONTROLLER.to_owned()))
    }

    fn get_application_enabled_setting(&self, _: Caller, _: Option<String>, _: i32) -> Result<i32> {
        Ok(0)
    }

    fn is_package_suspended_for_user(&self, _: Caller, _: Option<String>, _: i32) -> Result<bool> {
        Ok(false)
    }

    fn is_instant_app(&self, _: Caller, _: Option<String>, _: i32) -> Result<bool> {
        Ok(false)
    }

    fn is_safe_mode(&self, _: Caller) -> Result<bool> {
        Ok(false)
    }

    fn is_protected_broadcast(&self, _: Caller, _: Option<String>) -> Result<bool> {
        Ok(false)
    }

    fn can_request_package_installs(
        &self,
        _: Caller,
        name: Option<String>,
        _: i32,
    ) -> Result<bool> {
        let app = self.app(name.as_deref());
        Ok(app.is_some_and(|app| app.is_granted(INSTALLS)))
    }

    fn notify_package_use(&self, _: Caller, _: Option<String>, _: i32) -> Result<()> {
        Ok(())
    }

    fn notify_dex_load(&self, _: Caller, _: &mut Reader, _: &mut Writer) -> Result<()> {
        Ok(())
    }

    fn get_installer_package_name(
        &self,
        _: Caller,
        name: Option<String>,
    ) -> Result<Option<String>> {
        let app = self.app(name.as_deref());
        Ok(app.and_then(|app| app.installer().map(str::to_owned)))
    }

    fn get_install_source_info(
        &self,
        _: Caller,
        data: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        let name = data.optional_string()?;
        answer.i32(1);
        let app = self.app(name.as_deref());
        let installer = app.as_ref().and_then(|app| app.installer());
        answer.optional_string(installer);
        (0..2).for_each(|_| answer.optional_string(None));
        answer.optional_string(installer);
        answer.string8(None);
        answer.i32(0);
        Ok(())
    }

    fn get_splash_screen_theme(
        &self,
        _: Caller,
        _: Option<String>,
        _: i32,
    ) -> Result<Option<String>> {
        Ok(None)
    }

    fn get_harmful_app_warning(
        &self,
        _: Caller,
        _: Option<String>,
        _: i32,
    ) -> Result<Option<CharSequence>> {
        Ok(None)
    }

    fn get_home_activities(&self, _: Caller) -> Result<(Option<ComponentName>, Vec<ResolveInfo>)> {
        Ok((None, Vec::new()))
    }

    fn get_property_as_user(&self, _: Caller, _: &mut Reader, answer: &mut Writer) -> Result<()> {
        answer.i32(0);
        Ok(())
    }

    fn activity_supports_intent_as_user(
        &self,
        _: Caller,
        name: Option<ComponentName>,
        intent: Option<Intent>,
        mime_type: Option<String>,
        _: i32,
    ) -> Result<bool> {
        let (Some(name), Some(mut intent)) = (name, intent) else {
            return Ok(false);
        };
        intent.component = None;
        intent.package = Some(name.package.clone());
        let found = self
            .0
            .activities(&intent, mime_type.as_deref(), false, NO_DETAILS);
        Ok(found.iter().any(|found| match &found.answer {
            Answer::Activity(info) => is_named(&info.component, &name),
            _ => false,
        }))
    }

    fn get_package_installer(&self, _: Caller) -> Result<Option<Binder>> {
        let installer = Installer(Arc::clone(&self.0));
        Ok(Some(Binder::new(IPackageInstallerServer(installer))))
    }
}
