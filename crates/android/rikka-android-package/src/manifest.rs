use rikka_android_types::{
    ActivityInfo, ApplicationInfo, Attribution, Bundle, ComponentInfo, Host, IntentFilter,
    PackageItemInfo, PathPermission, PatternMatcher, PermissionInfo, ProviderInfo, ServiceInfo,
    Variant,
};

use crate::attributes as attr;
use crate::document::{Document, Element};
use crate::read::Value;
use crate::resources::{Resources, Selection};
use crate::{Error, Result};

const FIRST_SDK: i32 = 1;
const LAUNCHES_RESIZABLE: i32 = 24;
const NEEDS_EXPORTED: i32 = 31;
const NATIVE_HEAP_TAGGING: i32 = 1 << 31;

/// A part of an app with the intents it answers.
#[derive(Clone, Debug)]
pub struct Declared<T> {
    pub info: T,
    pub filters: Vec<IntentFilter>,
}

/// What an app offers to others by an address.
pub type Provider = Declared<ProviderInfo>;

/// Something of the device that an app uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feature {
    pub name: Option<String>,
    pub version: i32,
    pub gles_version: i32,
    pub is_required: bool,
}

/// Everything an app says about itself. The applications inside its parts are
/// left empty, for only its installation completes them.
#[derive(Clone, Debug)]
pub struct Manifest {
    pub package: String,
    /// The name of the split, for one that adds to an app.
    pub split: Option<String>,
    pub version_code: i64,
    pub version_name: Option<String>,
    pub shared_user: Option<String>,
    pub application: ApplicationInfo,
    pub activities: Vec<Declared<ActivityInfo>>,
    pub receivers: Vec<Declared<ActivityInfo>>,
    pub services: Vec<Declared<ServiceInfo>>,
    pub providers: Vec<Provider>,
    pub requested_permissions: Vec<String>,
    pub permissions: Vec<PermissionInfo>,
    pub features: Vec<Feature>,
    pub attributions: Vec<Attribution>,
    pub used_libraries: Vec<(String, bool)>,
    pub used_native_libraries: Vec<(String, bool)>,
}

pub(crate) struct Reading<'a> {
    pub(crate) package: String,
    pub(crate) resources: &'a Resources,
    pub(crate) selection: &'a Selection,
    pub(crate) target_sdk: i32,
}

impl Manifest {
    pub(crate) fn add(&mut self, split: &Self) {
        self.activities.extend(split.activities.iter().cloned());
        self.receivers.extend(split.receivers.iter().cloned());
        self.services.extend(split.services.iter().cloned());
        self.providers.extend(split.providers.iter().cloned());
        for permission in &split.requested_permissions {
            if !self.requested_permissions.contains(permission) {
                self.requested_permissions.push(permission.clone());
            }
        }
    }

    /// Understands a manifest with the values of the app's own resources.
    pub fn read(document: &Document, resources: &Resources, selection: &Selection) -> Result<Self> {
        let root = &document.root;
        if root.name != "manifest" {
            return Err(Error::Broken("manifest"));
        }
        let package = root.plain("package").ok_or(Error::Missing("name"))?;
        let split = root.plain("split");
        if !is_name(package) || !split.is_none_or(is_name) {
            return Err(Error::Broken("name"));
        }
        let mut reading = Reading {
            package: package.to_owned(),
            resources,
            selection,
            target_sdk: FIRST_SDK,
        };
        let sdk = root.all("uses-sdk").next();
        let of_sdk = |number| sdk.and_then(|sdk| reading.sdk(sdk, number));
        let min_sdk = of_sdk(attr::MIN_SDK_VERSION).unwrap_or(FIRST_SDK);
        reading.target_sdk = of_sdk(attr::TARGET_SDK_VERSION).unwrap_or(min_sdk);
        let version = i64::from(reading.int(root, attr::VERSION_CODE, 0) as u32);
        let major = i64::from(reading.int(root, attr::VERSION_CODE_MAJOR, 0));
        let mut manifest = Self {
            package: package.to_owned(),
            split: split.map(str::to_owned),
            version_code: major << 32 | version,
            version_name: reading.text(root, attr::VERSION_NAME),
            shared_user: reading.text(root, attr::SHARED_USER_ID),
            application: ApplicationInfo::default(),
            activities: Vec::new(),
            receivers: Vec::new(),
            services: Vec::new(),
            providers: Vec::new(),
            requested_permissions: reading.permissions(root),
            permissions: root
                .all("permission")
                .map(|element| reading.permission(element))
                .collect(),
            features: root
                .all("uses-feature")
                .map(|element| reading.feature(element))
                .collect(),
            attributions: root
                .all("attribution")
                .map(|element| Attribution {
                    tag: element.plain("tag").map(str::to_owned),
                    label: reading.reference(element, attr::LABEL),
                })
                .collect(),
            used_libraries: Vec::new(),
            used_native_libraries: Vec::new(),
        };
        let nothing = Element::default();
        let element = root.all("application").next().unwrap_or(&nothing);
        let mut application = reading.application(element);
        application.min_sdk = min_sdk;
        application.version_code = manifest.version_code;
        application.compile_sdk = reading.int(root, attr::COMPILE_SDK_VERSION, 0);
        application.compile_sdk_codename = reading.text(root, attr::COMPILE_SDK_VERSION_CODENAME);
        for child in &element.children {
            match child.name.as_str() {
                "activity" => {
                    manifest
                        .activities
                        .push(reading.activity(child, element, &application))
                }
                "activity-alias" => {
                    let alias = reading.alias(child, &manifest.activities, &application);
                    manifest.activities.extend(alias);
                }
                "receiver" => {
                    manifest
                        .receivers
                        .push(reading.activity(child, element, &application))
                }
                "service" => manifest.services.push(reading.service(child, &application)),
                "provider" => manifest
                    .providers
                    .push(reading.provider(child, &application)),
                "uses-library" => manifest.used_libraries.extend(reading.library(child)),
                "uses-native-library" => {
                    manifest
                        .used_native_libraries
                        .extend(reading.library(child));
                }
                _ => {}
            }
        }
        manifest.application = application;
        Ok(manifest)
    }
}

impl Reading<'_> {
    fn value<'a>(&'a self, element: &'a Element, number: u32) -> Option<&'a Value> {
        match &element.attribute(number)?.value {
            Value::Reference(reference) => self.resources.get(*reference, self.selection),
            value => Some(value),
        }
    }

    pub(crate) fn text(&self, element: &Element, number: u32) -> Option<String> {
        match self.value(element, number)? {
            Value::Text(text) => Some(text.clone()),
            Value::Int(value) => Some(value.to_string()),
            Value::Bool(value) => Some(value.to_string()),
            _ => element.attribute(number)?.text.clone(),
        }
    }

    fn int(&self, element: &Element, number: u32, default: i32) -> i32 {
        match self.value(element, number) {
            Some(Value::Int(value)) => *value,
            Some(Value::Text(text)) => text.parse().unwrap_or(default),
            _ => default,
        }
    }

    fn float(&self, element: &Element, number: u32) -> f32 {
        match self.value(element, number) {
            Some(Value::Float(value)) => *value,
            Some(Value::Int(value)) => *value as f32,
            _ => 0.0,
        }
    }

    fn choice(&self, element: &Element, number: u32) -> Option<bool> {
        match self.value(element, number)? {
            Value::Bool(value) => Some(*value),
            Value::Int(value) => Some(*value != 0),
            Value::Text(text) => text.parse().ok(),
            _ => None,
        }
    }

    pub(crate) fn is(&self, element: &Element, number: u32, default: bool) -> bool {
        self.choice(element, number).unwrap_or(default)
    }

    pub(crate) fn reference(&self, element: &Element, number: u32) -> i32 {
        match element.attribute(number).map(|attribute| &attribute.value) {
            Some(Value::Reference(reference)) => *reference as i32,
            _ => 0,
        }
    }

    fn sdk(&self, element: &Element, number: u32) -> Option<i32> {
        const IN_THE_MAKING: i32 = 10_000;
        match self.value(element, number)? {
            Value::Int(value) => Some(*value),
            Value::Text(text) => Some(text.parse().unwrap_or(IN_THE_MAKING)),
            _ => None,
        }
    }

    fn flags(&self, element: &Element, flags: &[(u32, bool, i32)]) -> i32 {
        let set = flags
            .iter()
            .filter(|(number, default, _)| self.is(element, *number, *default));
        set.fold(0, |all, (_, _, flag)| all | flag)
    }

    fn class(&self, name: String) -> String {
        match name.find('.') {
            Some(0) => format!("{}{name}", self.package),
            Some(_) => name,
            None => format!("{}.{name}", self.package),
        }
    }

    fn class_of(&self, element: &Element, number: u32) -> Option<String> {
        self.text(element, number).map(|name| self.class(name))
    }

    fn process(&self, name: Option<String>) -> Option<String> {
        let name = name?;
        match name.strip_prefix(':') {
            Some(_) => Some(format!("{}{name}", self.package)),
            None => Some(name),
        }
    }

    fn item(&self, element: &Element) -> PackageItemInfo {
        let label = self.reference(element, attr::LABEL);
        PackageItemInfo {
            name: self.class_of(element, attr::NAME),
            package_name: Some(self.package.clone()),
            label,
            label_text: match label {
                0 => self.text(element, attr::LABEL),
                _ => None,
            },
            icon: self.reference(element, attr::ICON),
            logo: self.reference(element, attr::LOGO),
            meta_data: self.meta_data(element),
            banner: self.reference(element, attr::BANNER),
            show_user_icon: ANY_USER,
            is_archived: false,
        }
    }

    fn meta_data(&self, element: &Element) -> Option<Bundle> {
        let mut bundle = None;
        for data in element.all("meta-data") {
            let Some(name) = self.text(data, attr::NAME) else {
                continue;
            };
            let value = match self.reference(data, attr::RESOURCE) {
                0 => match self.value(data, attr::VALUE) {
                    Some(Value::Text(text)) => Variant::Text(text.clone()),
                    Some(Value::Int(value)) => Variant::Int(*value),
                    Some(Value::Bool(value)) => Variant::Bool(*value),
                    Some(Value::Float(value)) => Variant::Float(*value),
                    Some(Value::Color(value)) => Variant::Int(*value as i32),
                    _ => continue,
                },
                reference => Variant::Int(reference),
            };
            bundle = Some(bundle.unwrap_or_else(Bundle::new).with(name, value));
        }
        bundle
    }

    fn application(&self, element: &Element) -> ApplicationInfo {
        const SCREENS: i32 = 1 << 9 | 1 << 10 | 1 << 11 | 1 << 12 | 1 << 13 | 1 << 19;
        let mut info = ApplicationInfo::default();
        info.item = self.item(element);
        info.class_name = info.item.name.clone();
        info.task_affinity = self
            .process(self.text(element, attr::TASK_AFFINITY))
            .or_else(|| Some(self.package.clone()));
        info.permission = self.text(element, attr::PERMISSION);
        info.process_name = self
            .process(self.text(element, attr::PROCESS))
            .or_else(|| Some(self.package.clone()));
        info.theme = self.reference(element, attr::THEME);
        info.target_sdk = self.target_sdk;
        info.is_enabled = self.is(element, attr::ENABLED, true);
        info.flags = SCREENS
            | self.flags(
                element,
                &[
                    (attr::DEBUGGABLE, false, 1 << 1),
                    (attr::HAS_CODE, true, 1 << 2),
                    (attr::ALLOW_TASK_REPARENTING, false, 1 << 5),
                    (attr::ALLOW_BACKUP, true, 1 << 15),
                    (attr::LARGE_HEAP, false, 1 << 20),
                    (attr::SUPPORTS_RTL, false, 1 << 22),
                    (attr::IS_GAME, false, 1 << 25),
                    (attr::USES_CLEARTEXT_TRAFFIC, self.target_sdk < 28, 1 << 27),
                    (attr::EXTRACT_NATIVE_LIBS, true, 1 << 28),
                    (attr::HARDWARE_ACCELERATED, self.target_sdk >= 14, 1 << 29),
                    (attr::MULTI_ARCH, false, 1 << 31),
                ],
            );
        const CLEARS_DATA: i32 = 1 << 6;
        const INSTALLED: i32 = 1 << 23;
        info.flags |= CLEARS_DATA | INSTALLED;
        info.private_flags = NATIVE_HEAP_TAGGING
            | self.flags(
                element,
                &[
                    (attr::DIRECT_BOOT_AWARE, false, 1 << 6),
                    (
                        attr::REQUEST_LEGACY_EXTERNAL_STORAGE,
                        self.target_sdk < 29,
                        1 << 29,
                    ),
                ],
            )
            | match self.choice(element, attr::RESIZEABLE_ACTIVITY) {
                Some(true) => 1 << 10,
                Some(false) => 1 << 11,
                None if self.target_sdk >= LAUNCHES_RESIZABLE => 1 << 12,
                None => 0,
            };
        const ON_BACK_INVOKED: i32 = 1 << 3;
        info.private_flags_more = match self.choice(element, attr::ENABLE_ON_BACK_INVOKED_CALLBACK)
        {
            Some(true) => ON_BACK_INVOKED,
            _ => 0,
        };
        info.manage_space_activity = self.class_of(element, attr::MANAGE_SPACE_ACTIVITY);
        info.backup_agent = self.class_of(element, attr::BACKUP_AGENT);
        info.description = self.reference(element, attr::DESCRIPTION);
        info.ui_options = self.int(element, attr::UI_OPTIONS, 0);
        info.network_security_config = self.reference(element, attr::NETWORK_SECURITY_CONFIG);
        info.category = self.int(element, attr::APP_CATEGORY, -1);
        info.component_factory = self.class_of(element, attr::APP_COMPONENT_FACTORY);
        info.icon = info.item.icon;
        info.round_icon = self.reference(element, attr::ROUND_ICON);
        info.locale_config = self.reference(element, attr::LOCALE_CONFIG);
        info.zygote_preload = self.class_of(element, attr::ZYGOTE_PRELOAD_NAME);
        info.install_location = -1;
        info.target_sandbox = 1;
        info.hidden_api_policy = -1;
        info.gwp_asan_mode = -1;
        info.memory_tag_mode = -1;
        info.native_heap_zeroed = -1;
        info.private_compute_uid = -1;
        info
    }

    fn component(
        &self,
        element: &Element,
        application: &ApplicationInfo,
        has_filters: bool,
    ) -> ComponentInfo {
        let tags = self.text(element, attr::ATTRIBUTION_TAGS);
        ComponentInfo {
            item: self.item(element),
            application: ApplicationInfo::default(),
            process_name: self
                .process(self.text(element, attr::PROCESS))
                .or_else(|| application.process_name.clone()),
            split_name: None,
            attribution_tags: tags
                .map(|tags| tags.split('|').map(|tag| Some(tag.to_owned())).collect()),
            description: self.reference(element, attr::DESCRIPTION),
            is_enabled: self.is(element, attr::ENABLED, true),
            is_exported: self.is(
                element,
                attr::EXPORTED,
                has_filters && self.target_sdk < NEEDS_EXPORTED,
            ),
            is_direct_boot_aware: self.is(element, attr::DIRECT_BOOT_AWARE, false),
        }
    }

    fn activity(
        &self,
        element: &Element,
        around: &Element,
        application: &ApplicationInfo,
    ) -> Declared<ActivityInfo> {
        const RESIZEABLE: i32 = 2;
        const RESIZEABLE_BY_SDK: i32 = 1;
        const UNRESIZEABLE: i32 = 0;
        const PORTRAIT_UNSPECIFIED: i32 = -1;
        const DEFAULT_CHANGES: i32 = 0x3;
        let filters = self.filters(element);
        let is_resizeable = self
            .choice(element, attr::RESIZEABLE_ACTIVITY)
            .or_else(|| self.choice(around, attr::RESIZEABLE_ACTIVITY));
        let accelerated = self.is(around, attr::HARDWARE_ACCELERATED, self.target_sdk >= 14);
        let changes = self.int(element, attr::CONFIG_CHANGES, 0);
        let info = ActivityInfo {
            component: self.component(element, application, !filters.is_empty()),
            theme: self.reference(element, attr::THEME),
            launch_mode: self.int(element, attr::LAUNCH_MODE, 0),
            document_launch_mode: self.int(element, attr::DOCUMENT_LAUNCH_MODE, 0),
            permission: self
                .text(element, attr::PERMISSION)
                .or_else(|| application.permission.clone()),
            task_affinity: match element.attribute(attr::TASK_AFFINITY) {
                Some(_) => self.process(self.text(element, attr::TASK_AFFINITY)),
                None => application.task_affinity.clone(),
            },
            flags: self.flags(
                element,
                &[
                    (attr::MULTIPROCESS, false, 1),
                    (attr::FINISH_ON_TASK_LAUNCH, false, 1 << 1),
                    (attr::CLEAR_TASK_ON_LAUNCH, false, 1 << 2),
                    (attr::ALWAYS_RETAIN_TASK_STATE, false, 1 << 3),
                    (attr::STATE_NOT_NEEDED, false, 1 << 4),
                    (attr::EXCLUDE_FROM_RECENTS, false, 1 << 5),
                    (attr::ALLOW_TASK_REPARENTING, false, 1 << 6),
                    (attr::NO_HISTORY, false, 1 << 7),
                    (attr::HARDWARE_ACCELERATED, accelerated, 1 << 9),
                    (attr::IMMERSIVE, false, 1 << 11),
                    (attr::RELINQUISH_TASK_IDENTITY, false, 1 << 12),
                    (attr::AUTO_REMOVE_FROM_RECENTS, false, 1 << 13),
                    (attr::SUPPORTS_PICTURE_IN_PICTURE, false, 1 << 22),
                    (attr::SHOW_WHEN_LOCKED, false, 1 << 23),
                    (attr::TURN_SCREEN_ON, false, 1 << 24),
                ],
            ),
            private_flags: match self.choice(element, attr::ENABLE_ON_BACK_INVOKED_CALLBACK) {
                Some(true) => 1 << 2,
                Some(false) => 1 << 3,
                None => 0,
            },
            screen_orientation: self.int(element, attr::SCREEN_ORIENTATION, PORTRAIT_UNSPECIFIED),
            config_changes: changes | DEFAULT_CHANGES,
            soft_input_mode: self.int(element, attr::WINDOW_SOFT_INPUT_MODE, 0),
            ui_options: self.int(element, attr::UI_OPTIONS, application.ui_options),
            parent_activity: self.class_of(element, attr::PARENT_ACTIVITY_NAME),
            persistable_mode: self.int(element, attr::PERSISTABLE_MODE, 0),
            max_recents: self.int(element, attr::MAX_RECENTS, 16),
            resize_mode: match is_resizeable {
                Some(true) => RESIZEABLE,
                Some(false) => UNRESIZEABLE,
                None if self.target_sdk >= LAUNCHES_RESIZABLE => RESIZEABLE_BY_SDK,
                None => UNRESIZEABLE,
            },
            rotation_animation: -1,
            color_mode: self.int(element, attr::COLOR_MODE, 0),
            max_aspect_ratio: self.float(element, attr::MAX_ASPECT_RATIO),
            min_aspect_ratio: self.float(element, attr::MIN_ASPECT_RATIO),
            ..ActivityInfo::default()
        };
        Declared { info, filters }
    }

    fn alias(
        &self,
        element: &Element,
        activities: &[Declared<ActivityInfo>],
        application: &ApplicationInfo,
    ) -> Option<Declared<ActivityInfo>> {
        const TARGET_ACTIVITY: u32 = 0x0101_0202;
        let target = self.class_of(element, TARGET_ACTIVITY)?;
        let of_target = activities
            .iter()
            .find(|activity| activity.info.component.item.name.as_ref() == Some(&target))?;
        let filters = self.filters(element);
        let mut info = of_target.info.clone();
        let mut component = self.component(element, application, !filters.is_empty());
        let item = &of_target.info.component.item;
        if component.item.label == 0 && component.item.label_text.is_none() {
            component.item.label = item.label;
            component.item.label_text.clone_from(&item.label_text);
        }
        if component.item.icon == 0 {
            component.item.icon = item.icon;
        }
        component
            .process_name
            .clone_from(&info.component.process_name);
        info.component = component;
        info.target_activity = Some(target);
        if let Some(permission) = self.text(element, attr::PERMISSION) {
            info.permission = Some(permission);
        }
        Some(Declared { info, filters })
    }

    fn service(&self, element: &Element, application: &ApplicationInfo) -> Declared<ServiceInfo> {
        let filters = self.filters(element);
        let info = ServiceInfo {
            component: self.component(element, application, !filters.is_empty()),
            permission: self
                .text(element, attr::PERMISSION)
                .or_else(|| application.permission.clone()),
            flags: self.flags(
                element,
                &[
                    (attr::STOP_WITH_TASK, false, 1),
                    (attr::ISOLATED_PROCESS, false, 1 << 1),
                    (attr::EXTERNAL_SERVICE, false, 1 << 2),
                ],
            ),
            foreground_service_type: self.int(element, attr::FOREGROUND_SERVICE_TYPE, 0),
        };
        Declared { info, filters }
    }

    fn provider(&self, element: &Element, application: &ApplicationInfo) -> Provider {
        let permission = self
            .text(element, attr::PERMISSION)
            .or_else(|| application.permission.clone());
        let patterns = element
            .all("grant-uri-permission")
            .flat_map(|pattern| self.paths(pattern))
            .map(Some)
            .collect::<Vec<_>>();
        let paths = element.all("path-permission").flat_map(|element| {
            let both = self.text(element, attr::PERMISSION);
            let read = self
                .text(element, attr::READ_PERMISSION)
                .or_else(|| both.clone());
            let write = self.text(element, attr::WRITE_PERMISSION).or(both);
            self.paths(element).into_iter().map(move |path| {
                Some(PathPermission {
                    path,
                    read_permission: read.clone(),
                    write_permission: write.clone(),
                })
            })
        });
        let paths: Vec<_> = paths.collect();
        let info = ProviderInfo {
            component: self.component(element, application, false),
            authority: self.text(element, attr::AUTHORITIES),
            read_permission: self
                .text(element, attr::READ_PERMISSION)
                .or_else(|| permission.clone()),
            write_permission: self.text(element, attr::WRITE_PERMISSION).or(permission),
            grants_uri_permissions: self.is(element, attr::GRANT_URI_PERMISSIONS, false)
                || !patterns.is_empty(),
            forces_uri_permissions: self.is(element, attr::FORCE_URI_PERMISSIONS, false),
            uri_permission_patterns: (!patterns.is_empty()).then_some(patterns),
            path_permissions: (!paths.is_empty()).then_some(paths),
            is_multiprocess: self.is(element, attr::MULTIPROCESS, false),
            init_order: self.int(element, attr::INIT_ORDER, 0),
            flags: 0,
            is_syncable: self.is(element, attr::SYNCABLE, false),
        };
        Declared {
            info,
            filters: self.filters(element),
        }
    }

    fn permission(&self, element: &Element) -> PermissionInfo {
        PermissionInfo {
            item: PackageItemInfo {
                name: self.text(element, attr::NAME),
                ..self.item(element)
            },
            protection_level: self.int(element, attr::PROTECTION_LEVEL, 0),
            group: self.text(element, attr::PERMISSION_GROUP),
            description: self.reference(element, attr::DESCRIPTION),
            ..PermissionInfo::default()
        }
    }

    fn permissions(&self, root: &Element) -> Vec<String> {
        let mut permissions = Vec::new();
        for element in &root.children {
            let is_wanted = matches!(
                element.name.as_str(),
                "uses-permission" | "uses-permission-sdk-23" | "uses-permission-sdk-m"
            );
            let last_sdk = self.int(element, attr::MAX_SDK_VERSION, i32::MAX);
            if !is_wanted || last_sdk < i32::from(self.selection.sdk) {
                continue;
            }
            let name = self.text(element, attr::NAME);
            permissions.extend(name.filter(|name| !permissions.contains(name)));
        }
        permissions
    }

    fn feature(&self, element: &Element) -> Feature {
        Feature {
            name: self.text(element, attr::NAME),
            version: self.int(element, attr::VERSION, 0),
            gles_version: self.int(element, attr::GL_ES_VERSION, 0),
            is_required: self.is(element, attr::REQUIRED, true),
        }
    }

    fn library(&self, element: &Element) -> Option<(String, bool)> {
        let name = self.text(element, attr::NAME)?;
        Some((name, self.is(element, attr::REQUIRED, true)))
    }

    fn filters(&self, element: &Element) -> Vec<IntentFilter> {
        let filters = element
            .all("intent-filter")
            .map(|element| self.filter(element));
        filters.collect()
    }

    fn filter(&self, element: &Element) -> IntentFilter {
        let mut filter = IntentFilter {
            priority: self.int(element, attr::PRIORITY, 0),
            order: self.int(element, attr::ORDER, 0),
            is_verified: self.is(element, attr::AUTO_VERIFY, false),
            ..IntentFilter::default()
        };
        filter.actions = element
            .all("action")
            .map(|action| self.text(action, attr::NAME))
            .collect();
        let categories: Vec<_> = element
            .all("category")
            .map(|category| self.text(category, attr::NAME))
            .collect();
        filter.categories = (!categories.is_empty()).then_some(categories);
        for data in element.all("data") {
            if let Some(scheme) = self.text(data, attr::SCHEME) {
                filter.schemes.get_or_insert_default().push(Some(scheme));
            }
            if let Some(kind) = self.text(data, attr::MIME_TYPE) {
                let kind = match kind.strip_suffix("/*") {
                    Some(main) => {
                        filter.has_static_partial_types = true;
                        main.to_owned()
                    }
                    None => kind,
                };
                filter
                    .static_types
                    .get_or_insert_default()
                    .push(Some(kind.clone()));
                filter.types.get_or_insert_default().push(Some(kind));
            }
            if let Some(host) = self.text(data, attr::HOST) {
                let own = host.strip_prefix('*');
                filter.hosts.push(Host {
                    is_wild: own.is_some(),
                    host: Some(own.unwrap_or(&host).to_owned()),
                    port: self
                        .text(data, attr::PORT)
                        .and_then(|port| port.parse().ok())
                        .unwrap_or(-1),
                    original: Some(host),
                });
            }
            for (number, kind) in [
                (attr::SSP, 0),
                (attr::SSP_PREFIX, 1),
                (attr::SSP_PATTERN, 2),
            ] {
                let pattern = self.text(data, number);
                filter
                    .scheme_specific_parts
                    .extend(pattern.map(|text| matcher(text, kind)));
            }
            filter.paths.extend(self.paths(data));
        }
        filter
    }

    fn paths(&self, element: &Element) -> Vec<PatternMatcher> {
        [
            (attr::PATH, 0),
            (attr::PATH_PREFIX, 1),
            (attr::PATH_PATTERN, 2),
            (attr::PATH_SUFFIX, 4),
        ]
        .into_iter()
        .filter_map(|(number, kind)| Some(matcher(self.text(element, number)?, kind)))
        .collect()
    }
}

const ANY_USER: i32 = -10_000;

fn matcher(pattern: String, kind: i32) -> PatternMatcher {
    PatternMatcher {
        pattern: Some(pattern),
        kind,
        parsed: None,
    }
}

fn is_name(text: &str) -> bool {
    let is_known = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
    text.split('.')
        .all(|part| !part.is_empty() && part.chars().all(is_known))
}
