use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rikka_android_home::Edition;
use rikka_android_package::{
    AppFiles, Declared, Duty, Manifest, Package, Resources, Selection, Value,
};
use rikka_android_root::{APP_START, SYSTEM};
use rikka_android_types::{
    ActivityInfo, ApplicationInfo, ComponentInfo, PackageInfo, PermissionInfo, ProviderInfo,
    ServiceInfo, Signature, SigningInfo,
};
use rikka_types::unix_millis;

use crate::drafts::Draft;
use crate::google;
use crate::libraries::Libraries;
use crate::signing::{Capability, Signing};
use crate::store::Store;
use crate::{Device, Error, Keeper, Result, System};

pub(crate) const ANDROID: &str = "android";
pub(crate) const ANY_USER_GRANT: u32 = 1000;
const APPS: &str = "app";
const APEX: &str = "apex";
const USERS: &str = "system/users.json";
const RECORDS: &str = "system/packages.json";
pub(crate) const BASE: &str = "base.apk";
const SPLIT_PREFIX: &str = "split_";
pub(crate) const PACKAGE_KIND: &str = "apk";
const NATIVE_PROCESSOR: &str = "x86_64";
pub(crate) const TRANSLATED_PROCESSOR: &str = "arm64-v8a";
const PROCESSORS: [&str; 2] = [NATIVE_PROCESSOR, TRANSLATED_PROCESSOR];
const FRAMEWORK: &str = "framework/framework-res.apk";
const SYSTEM_APPS: [&str; 4] = [
    "system/app",
    "system/priv-app",
    "product/app",
    "product/priv-app",
];

pub(crate) const IS_SYSTEM: i32 = 1;
const IS_PRIVILEGED: i32 = 1 << 3;
const EXTRACTS_LIBRARIES: i32 = 1 << 28;
const AS_DECLARED: i32 = 0;
const ENABLED: i32 = 1;
const META_DATA: i64 = 1 << 7;
pub(crate) const NO_DETAILS: i64 = 0;
const PRIVATE_FOLDER: u32 = 0o700;
const OWN_FOLDERS: [&str; 2] = ["user/0", "user_de/0"];

const PROTECTION_MASK: i32 = 0xf;
const NORMAL: i32 = 0;
const DANGEROUS: i32 = 1;
const SIGNATURE: i32 = 2;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Record {
    user: u32,
    #[serde(flatten)]
    signing: Signing,
    granted: BTreeSet<String>,
    #[serde(default)]
    refusals: BTreeMap<String, u32>,
    installed_at: i64,
    updated_at: i64,
    #[serde(default)]
    components: BTreeMap<String, i32>,
    #[serde(default)]
    installer: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Examined {
    pub(crate) files: AppFiles,
    duties: Vec<Duty>,
    processor: Option<&'static str>,
    signing: Signing,
}

impl Examined {
    pub(crate) fn of(files: &[PathBuf], device: &Device) -> Result<Self> {
        let selection = device.selection();
        let mut files = AppFiles::open(files, &selection, &PROCESSORS)?;
        let signers = files.verify()?;
        let manifest = files.manifest();
        let name = manifest.package.clone();
        if manifest.application.min_sdk > Device::SDK {
            return Err(Error::TooNew(name));
        }
        let processors = files.processors();
        let processor = processor(&files);
        if processor.is_none() && !processors.is_empty() {
            return Err(Error::Processor {
                name,
                processors: Vec::from_iter(processors).join(", "),
            });
        }
        Ok(Self {
            duties: duties_of(files.duties(&selection), &name),
            files,
            processor,
            signing: Signing::of(&signers),
        })
    }

    pub(crate) fn extract_libraries(&mut self, folder: &Path) -> Result<()> {
        let extracts = self.files.manifest().application.flags & EXTRACTS_LIBRARIES != 0;
        let Some(processor) = self.processor.filter(|_| extracts) else {
            return Ok(());
        };
        let libraries = folder.join("lib").join(processor);
        fs::create_dir_all(&libraries)?;
        Ok(self.files.extract_libraries(processor, &libraries)?)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Installed {
    pub(crate) manifest: Manifest,
    pub(crate) resources: Resources,
    pub(crate) application: ApplicationInfo,
    record: Record,
    duties: Vec<Duty>,
}

#[derive(Clone, Debug)]
struct Definition {
    package: String,
    info: PermissionInfo,
}

#[derive(Debug)]
pub(crate) struct Packages {
    data: PathBuf,
    libraries: Libraries,
    installed: BTreeMap<String, Arc<Installed>>,
    permissions: BTreeMap<String, Definition>,
    users: BTreeMap<String, u32>,
    known_users: Store,
    records: Store,
}

fn now() -> i64 {
    unix_millis() as i64
}

impl Packages {
    pub(crate) fn load(android: &Path, data: &Path, device: &Device) -> Result<Self> {
        let (known_users, users) = Store::open(data.join(USERS))?;
        let (record_store, records): (_, BTreeMap<String, Record>) =
            Store::open(data.join(RECORDS))?;
        fs::create_dir_all(data.join(APPS))?;
        let mut packages = Self {
            data: data.to_owned(),
            libraries: Libraries::load(android)?,
            installed: BTreeMap::new(),
            permissions: BTreeMap::new(),
            users,
            known_users,
            records: record_store,
        };
        let selection = device.selection();
        let framework = android.join("system").join(FRAMEWORK);
        packages.users.extend(
            records
                .iter()
                .map(|(name, record)| (name.clone(), record.user)),
        );
        packages.add_system(&framework, &format!("/system/{FRAMEWORK}"), &selection)?;
        let system_apps = SYSTEM_APPS.map(str::to_owned).into_iter();
        for folder in system_apps.chain(apex_app_folders(android)) {
            let Ok(apps) = fs::read_dir(android.join(&folder)) else {
                continue;
            };
            for app in apps.flatten() {
                let name = app.file_name().to_string_lossy().into_owned();
                let base = name.split('@').next().unwrap_or_default();
                let file = app.path().join(format!("{base}.apk"));
                let inside = format!("/{folder}/{name}/{base}.apk");
                if let Err(error) = packages.add_system(&file, &inside, &selection) {
                    tracing::warn!(%error, name, "failed to read app of android");
                }
            }
        }
        packages.known_users.save(&packages.users)?;
        for (name, mut record) in records {
            let files = package_files(&packages.data.join(APPS).join(&name));
            match AppFiles::open(&files, &selection, &PROCESSORS) {
                Ok(mut files) => {
                    let duties = duties_of(files.duties(&selection), &name);
                    match files.signers().map(|signers| Signing::of(&signers)) {
                        Ok(signing) if signing.trusts(&record.signing, Capability::Update) => {
                            record.signing = signing;
                        }
                        Ok(_) => {}
                        Err(error) => {
                            tracing::warn!(%error, name, "failed to read who signed app");
                        }
                    }
                    packages.insert(&files, duties, record);
                }
                Err(error) => tracing::warn!(%error, name, "failed to read installed app"),
            }
        }
        packages.settle_grants();
        Ok(packages)
    }

    fn save(&self) -> Result<()> {
        let records: BTreeMap<_, _> = self
            .installed
            .iter()
            .filter(|(_, app)| !app.is_system())
            .map(|(name, app)| (name, &app.record))
            .collect();
        self.records.save(&records)
    }

    fn add_system(&mut self, file: &Path, inside: &str, selection: &Selection) -> Result<()> {
        let mut package = Package::open(file, selection)?;
        let duties = duties_of(package.duties(selection), inside);
        let signers = package.signers()?;
        let manifest = package.manifest();
        let user = match manifest.shared_user.as_deref() {
            Some("android.uid.system") => SYSTEM,
            _ if manifest.package == ANDROID => SYSTEM,
            _ => self.user_of(&manifest.package),
        };
        self.permissions.extend(definitions(manifest));
        let record = Record {
            user,
            signing: Signing::of(&signers),
            granted: manifest.requested_permissions.iter().cloned().collect(),
            refusals: BTreeMap::new(),
            installed_at: 0,
            updated_at: 0,
            components: BTreeMap::new(),
            installer: None,
        };
        let mut application = manifest.application.clone();
        application.flags |= IS_SYSTEM;
        if inside.contains("/priv-app/") {
            application.private_flags |= IS_PRIVILEGED;
        }
        let folder = inside.rsplit_once('/').map_or(inside, |(folder, _)| folder);
        let processors = package.processors();
        let processor = processors
            .contains(NATIVE_PROCESSOR)
            .then_some(NATIVE_PROCESSOR);
        complete(&mut application, manifest, user, inside, folder, processor);
        self.libraries.link(&mut application, manifest);
        if processor.is_some() {
            let libraries = format!("{inside}!/lib/{NATIVE_PROCESSOR}");
            application.native_library_dir = Some(libraries);
        }
        let app = Installed {
            manifest: manifest.clone(),
            resources: package.resources().clone(),
            application,
            record,
            duties,
        };
        self.installed
            .insert(manifest.package.clone(), Arc::new(app));
        Ok(())
    }

    fn insert(&mut self, package: &AppFiles, duties: Vec<Duty>, record: Record) {
        let manifest = package.manifest();
        let folder = format!("/data/{APPS}/{}", manifest.package);
        let mut application = manifest.application.clone();
        let processor = processor(package);
        let file = format!("{folder}/{BASE}");
        complete(
            &mut application,
            manifest,
            record.user,
            &file,
            &folder,
            processor,
        );
        self.libraries.link(&mut application, manifest);
        let splits: Vec<_> = package.files().filter_map(|(split, _)| split).collect();
        if !splits.is_empty() {
            let files = splits
                .iter()
                .map(|split| Some(format!("{folder}/{}", split_file(split))));
            let files: Vec<_> = files.collect();
            let names = splits.iter().map(|split| Some((*split).to_owned()));
            application.split_names = Some(names.collect());
            application.split_source_dirs = Some(files.clone());
            application.split_public_source_dirs = Some(files);
        }
        let app = Installed {
            manifest: manifest.clone(),
            resources: package.resources().clone(),
            application,
            record,
            duties,
        };
        self.forget_definitions(&manifest.package);
        for (name, definition) in definitions(manifest) {
            self.permissions.entry(name).or_insert(definition);
        }
        self.installed
            .insert(manifest.package.clone(), Arc::new(app));
    }

    pub(crate) fn libraries(&self) -> &Libraries {
        &self.libraries
    }

    pub(crate) fn user_of(&mut self, package: &str) -> u32 {
        if let Some(user) = self.users.get(package) {
            return *user;
        }
        let taken: BTreeSet<_> = self.users.values().copied().collect();
        let free = (APP_START..)
            .find(|user| !taken.contains(user))
            .unwrap_or(APP_START);
        self.users.insert(package.to_owned(), free);
        free
    }

    pub(crate) fn check(&self, examined: &Examined) -> Result<()> {
        let name = &examined.files.manifest().package;
        if google::is_forged(name, &examined.signing) {
            return Err(Error::Forged(name.clone()));
        }
        let is_foreign = self.installed.get(name).is_some_and(|before| {
            let is_update = examined
                .signing
                .trusts(&before.record.signing, Capability::Update);
            before.is_system() || !is_update
        });
        match is_foreign {
            true => Err(Error::OtherSigner(name.clone())),
            false => Ok(()),
        }
    }

    pub(crate) fn install(
        &mut self,
        draft: &Draft,
        installer: Option<&str>,
    ) -> Result<Arc<Installed>> {
        let examined = &draft.examined;
        self.check(examined)?;
        let manifest = examined.files.manifest();
        let name = manifest.package.clone();
        let user = self.user_of(&name);
        draft.put_into(&self.data.join(APPS).join(&name))?;
        let record = match self.installed.get(&name) {
            Some(before) => before.record.clone(),
            None => Record {
                user,
                signing: Signing::default(),
                granted: match google::is_replacement(&examined.signing) {
                    true => manifest.requested_permissions.iter().cloned().collect(),
                    false => BTreeSet::new(),
                },
                refusals: BTreeMap::new(),
                installed_at: now(),
                updated_at: 0,
                components: BTreeMap::new(),
                installer: None,
            },
        };
        let record = Record {
            signing: examined.signing.clone(),
            updated_at: now(),
            installer: installer.map(str::to_owned).or(record.installer),
            ..record
        };
        self.insert(&examined.files, examined.duties.clone(), record);
        self.settle_grants();
        self.save()?;
        Ok(Arc::clone(&self.installed[&name]))
    }

    fn settle_grants(&mut self) {
        let is_settled = |app: &Installed, is_google: bool, name: &String| {
            let Some(known) = self.permissions.get(name) else {
                return false;
            };
            let level = known.info.protection_level & PROTECTION_MASK;
            if [NORMAL, DANGEROUS].contains(&level) {
                return level == NORMAL;
            }
            let definer = self.installed.get(&known.package);
            definer.is_some_and(|definer| {
                is_google && (definer.is_system() || definer.google().is_some())
                    || level == SIGNATURE && definer.is_kin_of(app, Capability::Permission)
            })
        };
        let settled: Vec<_> = self
            .installed
            .iter()
            .filter(|(_, app)| !app.is_system())
            .map(|(name, app)| {
                let is_google = app.google().is_some();
                let requested = app.manifest.requested_permissions.iter();
                let settled = requested
                    .filter(|name| is_settled(app, is_google, name))
                    .cloned();
                (name.clone(), Vec::from_iter(settled))
            })
            .collect();
        for (name, settled) in settled {
            if let Some(app) = self.installed.get_mut(&name)
                && settled.iter().any(|name| !app.is_granted(name))
            {
                Arc::make_mut(app).record.granted.extend(settled);
            }
        }
    }

    fn forget_definitions(&mut self, package: &str) {
        self.permissions
            .retain(|_, definition| definition.package != package);
    }

    pub(crate) fn enable(&mut self, name: &str, class: &str, setting: i32) -> Result<bool> {
        let setting = Some(setting).filter(|setting| *setting != AS_DECLARED);
        let Some(app) = self.installed.get_mut(name) else {
            return Ok(false);
        };
        if app.record.components.get(class) == setting.as_ref() {
            return Ok(false);
        }
        let components = &mut Arc::make_mut(app).record.components;
        match setting {
            Some(setting) => components.insert(class.to_owned(), setting),
            None => components.remove(class),
        };
        self.save().map(|()| true)
    }

    pub(crate) fn remove(&mut self, name: &str) -> Result<()> {
        let is_removable = self.installed.get(name).is_some_and(|app| !app.is_system());
        if !is_removable {
            return Err(Error::NotInstalled(name.to_owned()));
        }
        self.installed.remove(name);
        self.forget_definitions(name);
        self.save()
    }

    pub(crate) fn grant(&mut self, name: &str, permission: &str, is_granted: bool) -> Result<()> {
        let app = self
            .installed
            .get_mut(name)
            .ok_or_else(|| Error::NotInstalled(name.to_owned()))?;
        let app = Arc::make_mut(app);
        match is_granted {
            true => app.record.granted.insert(permission.to_owned()),
            false => app.record.granted.remove(permission),
        };
        app.record.refusals.remove(permission);
        self.save()
    }

    pub(crate) fn refuse(&mut self, name: &str, permission: &str) -> Result<()> {
        let app = self
            .installed
            .get_mut(name)
            .ok_or_else(|| Error::NotInstalled(name.to_owned()))?;
        let refusals = &mut Arc::make_mut(app).record.refusals;
        *refusals.entry(permission.to_owned()).or_default() += 1;
        self.save()
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Arc<Installed>> {
        self.installed.get(name)
    }

    pub(crate) fn all(&self) -> impl Iterator<Item = &Arc<Installed>> {
        self.installed.values()
    }

    pub(crate) fn of_user(&self, user: u32) -> impl Iterator<Item = &Arc<Installed>> {
        self.all().filter(move |app| app.record.user == user)
    }

    pub(crate) fn permission(&self, name: &str) -> Option<&PermissionInfo> {
        self.permissions.get(name).map(|known| &known.info)
    }

    pub(crate) fn provider(
        &self,
        authority: &str,
        flags: i64,
    ) -> Option<(Arc<Installed>, ProviderInfo)> {
        self.all().find_map(|app| {
            let info = app.provider_of(authority)?;
            Some((Arc::clone(app), app.provider(info, flags)))
        })
    }
}

impl System {
    pub(crate) fn app_folder(&self, package: &str) -> PathBuf {
        self.place.data.join(APPS).join(package)
    }
}

pub(crate) fn remove_folders(data: &Path, keeper: &dyn Keeper, package: &str) -> io::Result<()> {
    let app = match fs::remove_dir_all(data.join(APPS).join(package)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    let stored =
        OWN_FOLDERS.map(|parent| keeper.remove_folder(&format!("/data/{parent}/{package}")));
    stored.into_iter().fold(app, Result::and)
}

pub(crate) fn make_folders(keeper: &dyn Keeper, package: &str, user: u32) -> io::Result<()> {
    OWN_FOLDERS.into_iter().try_for_each(|parent| {
        keeper.make_folder(&format!("/data/{parent}/{package}"), user, PRIVATE_FOLDER)
    })
}

fn apex_app_folders(android: &Path) -> impl Iterator<Item = String> {
    let packages = fs::read_dir(android.join(APEX))
        .into_iter()
        .flatten()
        .flatten();
    packages.flat_map(|package| {
        let name = package.file_name().to_string_lossy().into_owned();
        ["app", "priv-app"].map(|kind| format!("{APEX}/{name}/{kind}"))
    })
}

fn definitions(manifest: &Manifest) -> impl Iterator<Item = (String, Definition)> {
    manifest.permissions.iter().filter_map(|info| {
        let definition = Definition {
            package: manifest.package.clone(),
            info: info.clone(),
        };
        Some((info.item.name.clone()?, definition))
    })
}

fn duties_of(duties: rikka_android_package::Result<Vec<Duty>>, name: &str) -> Vec<Duty> {
    duties.unwrap_or_else(|error| {
        tracing::warn!(%error, name, "failed to read what services of app do");
        Vec::new()
    })
}

pub(crate) fn split_file(split: &str) -> String {
    format!("{SPLIT_PREFIX}{split}.{PACKAGE_KIND}")
}

fn package_files(folder: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    files
        .map(|file| file.path())
        .filter(|file| file.extension().is_some_and(|kind| kind == PACKAGE_KIND))
        .collect()
}

fn processor(package: &AppFiles) -> Option<&'static str> {
    let known = package.processors();
    PROCESSORS
        .into_iter()
        .find(|processor| known.contains(*processor))
}

fn complete(
    application: &mut ApplicationInfo,
    manifest: &Manifest,
    user: u32,
    file: &str,
    folder: &str,
    processor: Option<&str>,
) {
    let name = &manifest.package;
    let some = |text: String| Some(text);
    application.uid = user as i32;
    application.item.meta_data = None;
    application.source_dir = some(file.to_owned());
    application.public_source_dir = some(file.to_owned());
    application.scan_source_dir = some(folder.to_owned());
    application.scan_public_source_dir = some(folder.to_owned());
    application.data_dir = some(format!("/data/user/0/{name}"));
    application.credential_protected_data_dir = application.data_dir.clone();
    application.device_protected_data_dir = some(format!("/data/user_de/0/{name}"));
    application.primary_abi = processor.map(str::to_owned);
    application.native_library_root_dir = some(format!("{folder}/lib"));
    application.native_library_root_requires_isa = true;
    application.native_library_dir = some(format!(
        "{folder}/lib/{}",
        processor.unwrap_or(NATIVE_PROCESSOR)
    ));
    application.security_info = some(format!(
        "default:targetSdkVersion={}",
        application.target_sdk
    ));
    application.security_info_user = some(":complete".to_owned());
}

pub(crate) fn label(
    application: &ApplicationInfo,
    resources: &Resources,
    device: &Device,
) -> Option<String> {
    let item = &application.item;
    match resources.get(item.label as u32, &device.selection()) {
        Some(Value::Text(label)) => Some(label.clone()),
        _ => item.label_text.clone(),
    }
}

impl Installed {
    pub(crate) fn label(&self, device: &Device) -> Option<String> {
        label(&self.application, &self.resources, device)
    }

    pub(crate) fn text(&self, number: i32, device: &Device) -> Option<String> {
        match self.resources.get(number as u32, &device.selection()) {
            Some(Value::Text(text)) => Some(text.clone()),
            _ => None,
        }
    }

    pub(crate) fn google(&self) -> Option<Edition> {
        google::edition(self.name(), &self.record.signing)
    }

    pub(crate) fn duties(&self) -> &[Duty] {
        &self.duties
    }

    fn replaced_certificate(&self) -> Option<Vec<Vec<u8>>> {
        let shown = google::shown_certificate(&self.manifest, &self.record.signing);
        shown.map(|shown| vec![shown])
    }

    pub(crate) fn known_certificates(&self) -> Vec<Vec<u8>> {
        let signing = &self.record.signing;
        self.replaced_certificate()
            .or_else(|| signing.history())
            .unwrap_or_else(|| signing.certificates())
    }

    pub(crate) fn own_certificates(&self) -> Vec<Vec<u8>> {
        self.record.signing.certificates()
    }

    pub(crate) fn installer(&self) -> Option<&str> {
        self.record.installer.as_deref()
    }

    pub(crate) fn updated_at(&self) -> i64 {
        self.record.updated_at
    }

    fn refusals(&self, permission: &str) -> u32 {
        self.record.refusals.get(permission).copied().unwrap_or(0)
    }

    pub(crate) fn is_refused(&self, permission: &str) -> bool {
        self.refusals(permission) == 1
    }

    pub(crate) fn is_refused_for_good(&self, permission: &str) -> bool {
        self.refusals(permission) > 1
    }

    pub(crate) fn user(&self) -> u32 {
        self.record.user
    }

    pub(crate) fn name(&self) -> &str {
        &self.manifest.package
    }

    pub(crate) fn is_system(&self) -> bool {
        self.application.flags & IS_SYSTEM != 0
    }

    fn provider_of(&self, authority: &str) -> Option<&ProviderInfo> {
        let mut infos = self
            .manifest
            .providers
            .iter()
            .map(|provider| &provider.info);
        infos.find(|info| {
            let authorities = info.authority.as_deref().unwrap_or_default();
            authorities.split(';').any(|known| known == authority)
        })
    }

    pub(crate) fn provides(&self, authority: &str) -> bool {
        self.provider_of(authority).is_some()
    }

    pub(crate) fn is_kin_of(&self, other: &Self, with: Capability) -> bool {
        self.record.signing.is_kin_of(&other.record.signing, with)
    }

    pub(crate) fn is_made_with_unity(&self) -> bool {
        const LEFT_BY_UNITY: &str = "unity.splash-mode";
        let data = self.manifest.application.item.meta_data.as_ref();
        data.is_some_and(|data| data.get(LEFT_BY_UNITY).is_some())
    }

    pub(crate) fn expects_pointer(&self) -> bool {
        const FOR_COMPUTERS: &str = "android.hardware.type.pc";
        let mut features = self.manifest.features.iter();
        features.any(|feature| feature.name.as_deref() == Some(FOR_COMPUTERS))
    }

    pub(crate) fn is_granted(&self, permission: &str) -> bool {
        self.record.granted.contains(permission)
    }

    pub(crate) fn setting(&self, class: &str) -> i32 {
        let setting = self.record.components.get(class);
        setting.copied().unwrap_or(AS_DECLARED)
    }

    pub(crate) fn is_enabled(&self, info: &ComponentInfo) -> bool {
        match self.setting(info.item.name.as_deref().unwrap_or_default()) {
            AS_DECLARED => info.is_enabled,
            setting => setting == ENABLED,
        }
    }

    pub(crate) fn application(&self, flags: i64) -> ApplicationInfo {
        let mut application = self.application.clone();
        if flags & META_DATA != 0 {
            application.item.meta_data = self.manifest.application.item.meta_data.clone();
        }
        application
    }

    fn component(&self, info: &ComponentInfo, flags: i64) -> ComponentInfo {
        let mut component = ComponentInfo {
            application: self.application(flags),
            is_enabled: self.is_enabled(info),
            ..info.clone()
        };
        if flags & META_DATA == 0 {
            component.item.meta_data = None;
        }
        component
    }

    pub(crate) fn activity(&self, info: &ActivityInfo, flags: i64) -> ActivityInfo {
        ActivityInfo {
            component: self.component(&info.component, flags),
            ..info.clone()
        }
    }

    pub(crate) fn service(&self, info: &ServiceInfo, flags: i64) -> ServiceInfo {
        ServiceInfo {
            component: self.component(&info.component, flags),
            ..info.clone()
        }
    }

    pub(crate) fn provider(&self, info: &ProviderInfo, flags: i64) -> ProviderInfo {
        ProviderInfo {
            component: self.component(&info.component, flags),
            ..info.clone()
        }
    }

    pub(crate) fn package_info(&self, flags: i64) -> PackageInfo {
        const ACTIVITIES: i64 = 1;
        const RECEIVERS: i64 = 1 << 1;
        const SERVICES: i64 = 1 << 2;
        const PROVIDERS: i64 = 1 << 3;
        const SIGNATURES: i64 = 1 << 6;
        const PERMISSIONS: i64 = 1 << 12;
        const SIGNING: i64 = 1 << 27;
        const GRANTED: i32 = 2;
        const REQUIRED: i32 = 1;
        let manifest = &self.manifest;
        let is_asked = |flag| flags & flag != 0;
        fn all<T, U>(
            is_asked: bool,
            parts: &[Declared<T>],
            complete: impl Fn(&T) -> U,
        ) -> Option<Vec<Option<U>>> {
            let is_there = is_asked && !parts.is_empty();
            is_there.then(|| {
                parts
                    .iter()
                    .map(|part| Some(complete(&part.info)))
                    .collect()
            })
        }
        let own = &self.record.signing;
        let replaced = self.replaced_certificate();
        let signatures = |certificates: Vec<Vec<u8>>| -> Vec<_> {
            certificates
                .into_iter()
                .map(|certificate| Some(Signature { certificate }))
                .collect()
        };
        let requested = &manifest.requested_permissions;
        let has_permissions = is_asked(PERMISSIONS) && !requested.is_empty();
        PackageInfo {
            package_name: Some(manifest.package.clone()),
            version_code: manifest.version_code as i32,
            version_code_major: (manifest.version_code >> 32) as i32,
            version_name: manifest.version_name.clone(),
            application: Some(self.application(flags)),
            first_install_time: self.record.installed_at,
            last_update_time: self.record.updated_at,
            activities: all(is_asked(ACTIVITIES), &manifest.activities, |info| {
                self.activity(info, flags)
            }),
            receivers: all(is_asked(RECEIVERS), &manifest.receivers, |info| {
                self.activity(info, flags)
            }),
            services: all(is_asked(SERVICES), &manifest.services, |info| {
                self.service(info, flags)
            }),
            providers: all(is_asked(PROVIDERS), &manifest.providers, |info| {
                self.provider(info, flags)
            }),
            permissions: (is_asked(PERMISSIONS) && !manifest.permissions.is_empty())
                .then(|| manifest.permissions.iter().cloned().map(Some).collect()),
            requested_permissions: has_permissions
                .then(|| requested.iter().cloned().map(Some).collect()),
            requested_permissions_flags: has_permissions.then(|| {
                let flag =
                    |name: &String| REQUIRED | if self.is_granted(name) { GRANTED } else { 0 };
                requested.iter().map(flag).collect()
            }),
            signatures: is_asked(SIGNATURES)
                .then(|| signatures(replaced.clone().unwrap_or_else(|| own.oldest()))),
            signing: is_asked(SIGNING).then(|| SigningInfo {
                past: match replaced {
                    Some(_) => None,
                    None => own.history().map(signatures),
                },
                scheme: own.scheme(),
                signatures: Some(signatures(
                    replaced.clone().unwrap_or_else(|| own.certificates()),
                )),
            }),
            install_location: -1,
            compile_sdk: self.application.compile_sdk,
            compile_sdk_codename: self.application.compile_sdk_codename.clone(),
            ..PackageInfo::default()
        }
    }
}

pub(crate) fn is_asked_for(permission: &PermissionInfo) -> bool {
    permission.protection_level & PROTECTION_MASK == DANGEROUS
}
