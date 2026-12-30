use std::collections::BTreeMap;

use rikka_android_binder::{Error, Parcelable, Reader, Result, Writer};

use crate::codec::parcelables;
use crate::codecs::{
    Always, Bool, Choice, Extras, Float, Int, Items, List, Long, Maybe, Styled, Text, Text8,
};
use crate::{Bundle, Codec, IntentFilter, PatternMatcher, Variant};

const LIST_LIMIT: usize = 64 * 1024;

struct Dependencies;

impl Codec for Dependencies {
    type Value = Option<BTreeMap<i32, Vec<i32>>>;

    fn write(value: &Self::Value, parcel: &mut Writer) {
        let Some(value) = value else {
            return parcel.i32(-1);
        };
        parcel.list(value, |parcel, (key, numbers)| {
            parcel.i32(*key);
            Variant::Ints(numbers.clone()).write(parcel);
        });
    }

    fn read(parcel: &mut Reader) -> Result<Self::Value> {
        let Some(len) = parcel.len()? else {
            return Ok(None);
        };
        let entry = |parcel: &mut Reader| match (parcel.i32()?, Variant::read(parcel)?) {
            (key, Variant::Ints(numbers)) => Ok((key, numbers)),
            _ => Err(Error::Parcel),
        };
        (0..len)
            .map(|_| entry(parcel))
            .collect::<Result<_>>()
            .map(Some)
    }
}

struct Uuid;

impl Codec for Uuid {
    type Value = Option<u128>;

    fn write(value: &Self::Value, parcel: &mut Writer) {
        parcel.optional(*value, |parcel, value| {
            parcel.i64((value >> 64) as i64);
            parcel.i64(value as i64);
        });
    }

    fn read(parcel: &mut Reader) -> Result<Self::Value> {
        parcel.optional(|parcel| {
            let high = parcel.u64()?;
            Ok(u128::from(high) << 64 | u128::from(parcel.u64()?))
        })
    }
}

parcelables! {
    /// The package web views come from.
    WebViewProviderResponse {
        package: Maybe<PackageInfo>,
        status: Int,
    }

    /// What became of something an app wanted to do.
    NotedOperation {
        flags: Int,
        mode: Int,
        operation: Int,
    }

    /// What everything in a package has.
    PackageItemInfo {
        name: Text8,
        package_name: Text8,
        label: Int,
        label_text: Styled,
        icon: Int,
        logo: Int,
        meta_data: Extras,
        banner: Int,
        show_user_icon: Int,
        is_archived: Bool,
    }

    ClassNames {
        process: Text,
        class: Text,
    }

    ApplicationDetails {
        item: Always<PackageItemInfo>,
        task_affinity: Text8,
        permission: Text8,
        process_name: Text8,
        class_name: Text8,
        theme: Int,
        flags: Int,
        private_flags: Int,
        private_flags_more: Int,
        requires_smallest_width_dp: Int,
        compatible_width_limit_dp: Int,
        largest_width_limit_dp: Int,
        storage: Uuid,
        scan_source_dir: Text8,
        scan_public_source_dir: Text8,
        source_dir: Text8,
        public_source_dir: Text8,
        split_names: List<Text8>,
        split_source_dirs: List<Text8>,
        split_public_source_dirs: List<Text8>,
        split_dependencies: Dependencies,
        native_library_dir: Text8,
        secondary_native_library_dir: Text8,
        native_library_root_dir: Text8,
        native_library_root_requires_isa: Bool,
        primary_abi: Text8,
        secondary_abi: Text8,
        resource_dirs: List<Text8>,
        overlay_paths: List<Text8>,
        security_info: Text8,
        security_info_user: Text8,
        shared_library_files: List<Text8>,
        shared_libraries: List<Maybe<SharedLibraryInfo>>,
        optional_shared_libraries: List<Maybe<SharedLibraryInfo>>,
        data_dir: Text8,
        device_protected_data_dir: Text8,
        credential_protected_data_dir: Text8,
        uid: Int,
        private_compute_uid: Int,
        min_sdk: Int,
        target_sdk: Int,
        version_code: Long,
        is_enabled: Bool,
        enabled_setting: Int,
        install_location: Int,
        manage_space_activity: Text8,
        backup_agent: Text8,
        backup_agent_process: Int,
        description: Int,
        ui_options: Int,
        full_backup_content: Int,
        data_extraction_rules: Int,
        is_cross_profile: Bool,
        network_security_config: Int,
        category: Int,
        target_sandbox: Int,
        class_loader: Text8,
        split_class_loaders: List<Text8>,
        compile_sdk: Int,
        compile_sdk_codename: Text8,
        component_factory: Text8,
        icon: Int,
        round_icon: Int,
        hidden_api_policy: Int,
        is_hidden_until_installed: Bool,
        zygote_preload: Text8,
        zygote_preload_library: Text8,
        zygote_preload_function: Text8,
        gwp_asan_mode: Int,
        memory_tag_mode: Int,
        native_heap_zeroed: Int,
        requests_raw_storage: Choice,
        created_at: Long,
        class_names: Items<Always<ClassNames>>,
        locale_config: Int,
        allows_cross_uid_switch: Bool,
        page_size_flags: Int,
        is_lock_supported: Bool,
        is_lock_enabled: Bool,
        unaligned_libraries: List<Maybe<UnalignedLibrary>>,
        embedding_certificates: List<Text>,
    }

    UnalignedLibrary {
        name: Text,
        kind: Int,
    }

    VersionedPackage {
        name: Text8,
        version_code: Long,
    }

    WindowLayout {
        width: Int,
        complex_width: Int,
        width_fraction: Float,
        height: Int,
        complex_height: Int,
        height_fraction: Float,
        gravity: Int,
        min_width: Int,
        complex_min_width: Int,
        min_height: Int,
        complex_min_height: Int,
        affinity: Text8,
    }

    ActivityInfo {
        component: Always<ComponentInfo>,
        theme: Int,
        launch_mode: Int,
        document_launch_mode: Int,
        permission: Text8,
        task_affinity: Text8,
        target_activity: Text8,
        launch_token: Text8,
        flags: Int,
        private_flags: Int,
        screen_orientation: Int,
        config_changes: Int,
        soft_input_mode: Int,
        ui_options: Int,
        parent_activity: Text8,
        persistable_mode: Int,
        max_recents: Int,
        lock_task_launch_mode: Int,
        window_layout: Maybe<WindowLayout>,
        resize_mode: Int,
        requested_vr_component: Text8,
        rotation_animation: Int,
        color_mode: Int,
        max_aspect_ratio: Float,
        min_aspect_ratio: Float,
        supports_size_changes: Bool,
        embedding_certificates: List<Text>,
        required_display_category: Text8,
        content_permission_from_caller: Int,
    }

    ServiceInfo {
        component: Always<ComponentInfo>,
        permission: Text8,
        flags: Int,
        foreground_service_type: Int,
    }

    PathPermission {
        path: Always<PatternMatcher>,
        read_permission: Text,
        write_permission: Text,
    }

    ProviderInfo {
        component: Always<ComponentInfo>,
        authority: Text8,
        read_permission: Text8,
        write_permission: Text8,
        grants_uri_permissions: Bool,
        forces_uri_permissions: Bool,
        uri_permission_patterns: List<Maybe<PatternMatcher>>,
        path_permissions: List<Maybe<PathPermission>>,
        is_multiprocess: Bool,
        init_order: Int,
        flags: Int,
        is_syncable: Bool,
    }

    ProviderInfoList {
        providers: Items<Maybe<ProviderInfo>>,
    }

    PermissionInfo {
        item: Always<PackageItemInfo>,
        protection_level: Int,
        flags: Int,
        group: Text8,
        background_permission: Text8,
        description: Int,
        request: Int,
        description_text: Styled,
        known_certificates: List<Text>,
        purpose_target_sdk: Int,
        purposes: Always<Bundle>,
        general_purpose_target_sdk: Int,
        general_purposes: Always<Bundle>,
        purpose_string_target_sdk: Int,
    }

    FeatureInfo {
        name: Text8,
        version: Int,
        required_gles_version: Int,
        flags: Int,
    }

    Attribution {
        tag: Text,
        label: Int,
    }

    Signature {
        certificate: Bytes,
    }

    InstrumentationInfo {
        item: Always<PackageItemInfo>,
        target_package: Text8,
        target_processes: Text8,
        source_dir: Text8,
        public_source_dir: Text8,
        split_names: List<Text8>,
        split_source_dirs: List<Text8>,
        split_public_source_dirs: List<Text8>,
        split_dependencies: Dependencies,
        data_dir: Text8,
        device_protected_data_dir: Text8,
        credential_protected_data_dir: Text8,
        primary_abi: Text8,
        secondary_abi: Text8,
        native_library_dir: Text8,
        secondary_native_library_dir: Text8,
        handles_profiling: Bool,
        is_functional_test: Bool,
    }

    PackageInfo {
        package_name: Text8,
        split_names: List<Text8>,
        version_code: Int,
        version_code_major: Int,
        version_name: Text8,
        base_revision_code: Int,
        split_revision_codes: List<Int>,
        shared_user_id: Text8,
        shared_user_label: Int,
        application: Maybe<ApplicationInfo>,
        first_install_time: Long,
        last_update_time: Long,
        gids: List<Int>,
        activities: List<Maybe<ActivityInfo>>,
        receivers: List<Maybe<ActivityInfo>>,
        services: List<Maybe<ServiceInfo>>,
        providers: List<Maybe<ProviderInfo>>,
        instrumentation: List<Maybe<InstrumentationInfo>>,
        permissions: List<Maybe<PermissionInfo>>,
        requested_permissions: List<Text8>,
        requested_permissions_flags: List<Int>,
        requested_permissions_purposes: Extras,
        signatures: List<Maybe<Signature>>,
        config_preferences: List<Maybe<FeatureInfo>>,
        required_features: List<Maybe<FeatureInfo>>,
        feature_groups: List<Maybe<FeatureInfo>>,
        attributions: List<Maybe<Attribution>>,
        install_location: Int,
        is_stub: Bool,
        is_core_app: Bool,
        is_required_for_all_users: Bool,
        restricted_account_type: Text8,
        required_account_type: Text8,
        overlay_target: Text8,
        overlay_category: Text8,
        overlay_priority: Int,
        overlay_is_static: Bool,
        compile_sdk: Int,
        compile_sdk_codename: Text8,
        signing: Maybe<SigningInfo>,
        is_apex: Bool,
        is_active_apex: Bool,
        archived_at: Long,
        apex_package_name: ApexName,
        is_metadata_verified: Bool,
    }

    /// What answers an intent.
    ResolveInfo {
        component: Answering,
        filter: Maybe<IntentFilter>,
        priority: Int,
        preferred_order: Int,
        match_quality: Int,
        specific_index: Int,
        label: Int,
        label_text: Styled,
        icon: Int,
        resolve_package_name: Text8,
        target_user: Int,
        is_system: Bool,
        has_no_resource_id: Bool,
        icon_resource: Int,
        handles_all_web_data: Bool,
        is_auto_resolution_allowed: Bool,
        is_instant_app_available: Bool,
        user: Int,
    }
}

struct Bytes;

impl Codec for Bytes {
    type Value = Vec<u8>;

    fn write(value: &Self::Value, parcel: &mut Writer) {
        parcel.bytes(Some(value));
    }

    fn read(parcel: &mut Reader) -> Result<Self::Value> {
        parcel.bytes()?.ok_or(Error::Parcel)
    }
}

struct ApexName;

impl Codec for ApexName {
    type Value = Option<String>;

    fn write(value: &Self::Value, parcel: &mut Writer) {
        parcel.optional(value.as_deref(), |parcel, name| parcel.string8(Some(name)));
    }

    fn read(parcel: &mut Reader) -> Result<Self::Value> {
        parcel.optional(Reader::string8).map(Option::flatten)
    }
}

/// The part of an app that answers an intent.
#[derive(Clone, Debug)]
pub enum Answer {
    Activity(Box<ActivityInfo>),
    Service(ServiceInfo),
    Provider(ProviderInfo),
}

struct Answering;

impl Codec for Answering {
    type Value = Option<Answer>;

    fn write(value: &Self::Value, parcel: &mut Writer) {
        match value {
            Some(Answer::Activity(info)) => {
                parcel.i32(1);
                info.write(parcel);
            }
            Some(Answer::Service(info)) => {
                parcel.i32(2);
                info.write(parcel);
            }
            Some(Answer::Provider(info)) => {
                parcel.i32(3);
                info.write(parcel);
            }
            None => parcel.i32(0),
        }
    }

    fn read(parcel: &mut Reader) -> Result<Self::Value> {
        Ok(match parcel.i32()? {
            1 => Some(Answer::Activity(Box::new(Parcelable::read(parcel)?))),
            2 => Some(Answer::Service(Parcelable::read(parcel)?)),
            3 => Some(Answer::Provider(Parcelable::read(parcel)?)),
            _ => None,
        })
    }
}

/// An installed app.
#[derive(Clone, Debug, Default)]
pub struct ApplicationInfo(pub Box<ApplicationDetails>);

impl std::ops::Deref for ApplicationInfo {
    type Target = ApplicationDetails;

    fn deref(&self) -> &ApplicationDetails {
        &self.0
    }
}

impl std::ops::DerefMut for ApplicationInfo {
    fn deref_mut(&mut self) -> &mut ApplicationDetails {
        &mut self.0
    }
}

impl Parcelable for ApplicationInfo {
    fn write(&self, parcel: &mut Writer) {
        parcel.shared(|parcel| self.0.write(parcel));
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let at = parcel.position();
        let back = usize::try_from(parcel.i32()?).map_err(|_| Error::Parcel)?;
        if back == 0 {
            return Ok(Self(Box::new(Parcelable::read(parcel)?)));
        }
        let end = parcel.position();
        parcel.seek(
            (at + size_of::<i32>())
                .checked_sub(back)
                .ok_or(Error::Parcel)?,
        )?;
        let info = Self(Box::new(Parcelable::read(parcel)?));
        parcel.seek(end)?;
        Ok(info)
    }
}

/// What activities, services and providers have in common.
#[derive(Clone, Debug, Default)]
pub struct ComponentInfo {
    pub item: PackageItemInfo,
    pub application: ApplicationInfo,
    pub process_name: Option<String>,
    pub split_name: Option<String>,
    pub attribution_tags: Option<Vec<Option<String>>>,
    pub description: i32,
    pub is_enabled: bool,
    pub is_exported: bool,
    pub is_direct_boot_aware: bool,
}

const ENABLED: i32 = 1;
const EXPORTED: i32 = 1 << 1;
const DIRECT_BOOT_AWARE: i32 = 1 << 2;
const ARCHIVED: i32 = 1 << 3;
const INHERITS_PACKAGE_NAME: i32 = 1 << 4;
const INHERITS_PROCESS_NAME: i32 = 1 << 5;
const INHERITS_META_DATA: i32 = 1 << 6;
const INHERITS_LABEL: i32 = 1 << 7;
const INHERITS_ICON: i32 = 1 << 8;
const INHERITS_LOGO: i32 = 1 << 9;
const INHERITS_BANNER: i32 = 1 << 10;

impl Parcelable for ComponentInfo {
    fn write(&self, parcel: &mut Writer) {
        let item = &self.item;
        parcel.string8(item.name.as_deref());
        let flags = [
            (self.is_enabled, ENABLED),
            (self.is_exported, EXPORTED),
            (self.is_direct_boot_aware, DIRECT_BOOT_AWARE),
            (item.is_archived, ARCHIVED),
        ];
        parcel.i32(
            flags
                .iter()
                .filter(|(is_set, _)| *is_set)
                .map(|(_, flag)| flag)
                .sum(),
        );
        parcel.string8(item.package_name.as_deref());
        parcel.i32(item.label);
        Styled::write(&item.label_text, parcel);
        parcel.i32(item.icon);
        parcel.i32(item.logo);
        Extras::write(&item.meta_data, parcel);
        parcel.i32(item.banner);
        parcel.i32(item.show_user_icon);
        self.application.write(parcel);
        parcel.string8(self.process_name.as_deref());
        parcel.string8(self.split_name.as_deref());
        List::<Text8>::write(&self.attribution_tags, parcel);
        parcel.i32(self.description);
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let name = parcel.string8()?;
        let flags = parcel.i32()?;
        let own = |flag| flags & flag == 0;
        let mut item = PackageItemInfo {
            name,
            is_archived: !own(ARCHIVED),
            ..PackageItemInfo::default()
        };
        if own(INHERITS_PACKAGE_NAME) {
            item.package_name = parcel.string8()?;
        }
        if own(INHERITS_LABEL) {
            item.label = parcel.i32()?;
        }
        item.label_text = Styled::read(parcel)?;
        if own(INHERITS_ICON) {
            item.icon = parcel.i32()?;
        }
        if own(INHERITS_LOGO) {
            item.logo = parcel.i32()?;
        }
        if own(INHERITS_META_DATA) {
            item.meta_data = Bundle::read_optional(parcel)?;
        }
        if own(INHERITS_BANNER) {
            item.banner = parcel.i32()?;
        }
        item.show_user_icon = parcel.i32()?;
        let application = ApplicationInfo::read(parcel)?;
        let of_application = &application.item;
        if !own(INHERITS_PACKAGE_NAME) {
            item.package_name.clone_from(&of_application.package_name);
        }
        if !own(INHERITS_LABEL) {
            item.label = of_application.label;
        }
        if !own(INHERITS_ICON) {
            item.icon = of_application.icon;
        }
        if !own(INHERITS_LOGO) {
            item.logo = of_application.logo;
        }
        if !own(INHERITS_META_DATA) {
            item.meta_data.clone_from(&of_application.meta_data);
        }
        if !own(INHERITS_BANNER) {
            item.banner = of_application.banner;
        }
        let process_name = match own(INHERITS_PROCESS_NAME) {
            true => parcel.string8()?,
            false => application.process_name.clone(),
        };
        Ok(Self {
            item,
            application,
            process_name,
            split_name: parcel.string8()?,
            attribution_tags: List::<Text8>::read(parcel)?,
            description: parcel.i32()?,
            is_enabled: !own(ENABLED),
            is_exported: !own(EXPORTED),
            is_direct_boot_aware: !own(DIRECT_BOOT_AWARE),
        })
    }
}

/// A library other apps can use.
#[derive(Clone, Debug, Default)]
pub struct SharedLibraryInfo {
    pub path: Option<String>,
    pub package_name: Option<String>,
    pub code_paths: Option<Vec<Option<String>>>,
    pub name: Option<String>,
    pub version: i64,
    pub kind: i32,
    pub declaring_package: VersionedPackage,
    pub dependencies: Option<Vec<Option<SharedLibraryInfo>>>,
    pub is_native: bool,
    pub certificate_digests: Option<Vec<Option<String>>>,
}

const VERSIONED_PACKAGE: &str = "android.content.pm.VersionedPackage";

impl Parcelable for SharedLibraryInfo {
    fn write(&self, parcel: &mut Writer) {
        parcel.string8(self.path.as_deref());
        parcel.string8(self.package_name.as_deref());
        parcel.optional(self.code_paths.as_ref(), |parcel, paths| {
            parcel.list(paths, |parcel, path| parcel.string8(path.as_deref()));
        });
        parcel.string8(self.name.as_deref());
        parcel.i64(self.version);
        parcel.i32(self.kind);
        parcel.string(VERSIONED_PACKAGE);
        self.declaring_package.write(parcel);
        parcel.i32(-1);
        List::<Maybe<Self>>::write(&self.dependencies, parcel);
        parcel.bool(self.is_native);
        parcel.i32(-1);
        List::<Text>::write(&self.certificate_digests, parcel);
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let nobody = |parcel: &mut Reader| match parcel.len()? {
            None | Some(0) => Ok(()),
            Some(_) => Err(Error::Parcel),
        };
        let path = parcel.string8()?;
        let package_name = parcel.string8()?;
        let code_paths = parcel.optional(|parcel| parcel.list(Reader::string8))?;
        let name = parcel.string8()?;
        let version = parcel.i64()?;
        let kind = parcel.i32()?;
        if parcel.string()? != VERSIONED_PACKAGE {
            return Err(Error::Parcel);
        }
        let declaring_package = VersionedPackage::read(parcel)?;
        nobody(parcel)?;
        let dependencies = List::<Maybe<Self>>::read(parcel)?;
        let is_native = parcel.bool()?;
        nobody(parcel)?;
        Ok(Self {
            path,
            package_name,
            code_paths,
            name,
            version,
            kind,
            declaring_package,
            dependencies,
            is_native,
            certificate_digests: List::<Text>::read(parcel)?,
        })
    }
}

/// Who signed a package.
#[derive(Clone, Debug, Default)]
pub struct SigningInfo {
    pub signatures: Option<Vec<Option<Signature>>>,
    pub scheme: i32,
    pub past: Option<Vec<Option<Signature>>>,
}

impl Parcelable for SigningInfo {
    fn write(&self, parcel: &mut Writer) {
        let is_unknown = self.signatures.is_none();
        parcel.bool(is_unknown);
        if is_unknown {
            return;
        }
        List::<Maybe<Signature>>::write(&self.signatures, parcel);
        parcel.i32(self.scheme);
        parcel.i32(0);
        parcel.i32(-1);
        List::<Maybe<Signature>>::write(&self.past, parcel);
    }

    fn read(_: &mut Reader) -> Result<Self> {
        Err(Error::Parcel)
    }
}

/// A list too long for one parcel, a `ParceledListSlice` of Java.
#[derive(Clone, Debug, Default)]
pub struct ParceledList {
    class: &'static str,
    items: Vec<Writer>,
    received: Option<Writer>,
}

impl ParceledList {
    /// A list of objects of a class of Java.
    #[must_use]
    pub fn new<'a, T: Parcelable + 'a>(
        class: &'static str,
        items: impl IntoIterator<Item = &'a T>,
    ) -> Self {
        Self::written(class, items, |parcel, item| item.write(parcel))
    }

    /// The same for objects that `write` lays out.
    #[must_use]
    pub fn written<T>(
        class: &'static str,
        items: impl IntoIterator<Item = T>,
        write: impl Fn(&mut Writer, T),
    ) -> Self {
        Self::laid_out(class, items, Writer::new, write)
    }

    /// A list of a kind whose readers know texts they have read before by their
    /// numbers, a `PackageInfoList` of Java.
    #[must_use]
    pub fn numbering_values<T: Parcelable>(
        class: &'static str,
        items: impl IntoIterator<Item = T>,
    ) -> Self {
        Self::laid_out(class, items, Writer::numbering_values, |parcel, item| {
            item.write(parcel);
        })
    }

    fn laid_out<T>(
        class: &'static str,
        items: impl IntoIterator<Item = T>,
        begin: impl Fn() -> Writer,
        write: impl Fn(&mut Writer, T),
    ) -> Self {
        let items = items.into_iter().map(|item| {
            let mut parcel = begin();
            write(&mut parcel, item);
            parcel
        });
        Self {
            class,
            items: items.collect(),
            received: None,
        }
    }

    /// A list without anything in it.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// The items another program sent.
    pub fn read_items<T: Parcelable>(&self) -> Result<Vec<T>> {
        match &self.received {
            Some(received) => Self::take_items(&mut Reader::from(received.clone())),
            None => Ok(Vec::new()),
        }
    }

    pub(crate) fn take_items<T: Parcelable>(parcel: &mut Reader) -> Result<Vec<T>> {
        const MORE: u32 = 1;
        let count = parcel.len()?.unwrap_or(0);
        if count == 0 {
            return Ok(Vec::new());
        }
        let _class = parcel.optional_string()?;
        let mut items = Vec::new();
        while items.len() < count && parcel.bool()? {
            items.push(T::read(parcel)?);
        }
        if items.len() < count {
            let rest = parcel.binder()?.ok_or(Error::Parcel)?;
            while items.len() < count {
                let mut question = Writer::new();
                question.i32(items.len() as i32);
                let mut answer = rest.call(MORE, question)?;
                answer.status()?;
                let before = items.len();
                while items.len() < count && answer.bool()? {
                    items.push(T::read(&mut answer)?);
                }
                if items.len() == before {
                    return Err(Error::Parcel);
                }
            }
        }
        Ok(items)
    }

    fn write_from(&self, start: usize, parcel: &mut Writer) -> usize {
        let mut at = start;
        while at < self.items.len() && parcel.len() < LIST_LIMIT {
            parcel.i32(1);
            parcel.append(&self.items[at]);
            at += 1;
        }
        at
    }
}

struct Rest(ParceledList);

impl rikka_android_binder::Object for Rest {
    fn descriptor(&self) -> &str {
        ""
    }

    fn transact(&self, mut call: rikka_android_binder::Call) -> Result<Writer> {
        const MORE: u32 = 1;
        if call.code != MORE {
            return Err(Error::UnknownTransaction(call.code));
        }
        let start = usize::try_from(call.data.i32()?).map_err(|_| Error::Parcel)?;
        let mut answer = Writer::new();
        answer.status(None);
        if self.0.write_from(start, &mut answer) < self.0.items.len() {
            answer.i32(0);
        }
        Ok(answer)
    }
}

impl Parcelable for ParceledList {
    fn write(&self, parcel: &mut Writer) {
        parcel.i32(self.items.len() as i32);
        if self.items.is_empty() {
            return;
        }
        parcel.string(self.class);
        if self.write_from(0, parcel) < self.items.len() {
            parcel.i32(0);
            let rest = rikka_android_binder::Binder::new(Rest(self.clone()));
            parcel.binder(Some(&rest));
        }
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let received = parcel.section(parcel.remaining())?;
        Ok(Self {
            received: Some(received),
            ..Self::empty()
        })
    }
}
