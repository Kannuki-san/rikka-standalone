use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rikka_android_package::{
    AppFiles, Declared, Manifest, Package, Resources, Selection, Signer, Value,
};
use rikka_android_root::{APP_START, SYSTEM};
use rikka_android_types::{
    ActivityInfo, ApplicationInfo, ComponentInfo, PackageInfo, PermissionInfo, ProviderInfo,
    ServiceInfo, Signature, SigningInfo,
};

use crate::{Device, Error, Keeper, Result};

pub(crate) const ANDROID: &str = "android";
/// The user the system runs as, and the last one that may do everything.
pub(crate) const ANY_USER_GRANT: u32 = 1000;
const APPS: &str = "app";
const APEX: &str = "apex";
const USERS: &str = "system/users.json";
const RECORDS: &str = "system/packages.json";
const BASE: &str = "base.apk";
const SPLIT_PREFIX: &str = "split_";
const PACKAGE_KIND: &str = "apk";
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
/// How a part of an app is turned on or off.
const AS_DECLARED: i32 = 0;
const ENABLED: i32 = 1;
const PRIVATE_FOLDER: u32 = 0o700;

const PROTECTION_MASK: i32 = 0xf;
const NORMAL: i32 = 0;
const DANGEROUS: i32 = 1;

/// What is kept about an app beside its package.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Record {
    user: u32,
    /// The certificates of the signer in base 16.
    certificates: Vec<String>,
    scheme: i32,
    granted: BTreeSet<String>,
    /// How often the person has refused what the app asked for.
    #[serde(default)]
    refusals: BTreeMap<String, u32>,
    installed_at: i64,
    updated_at: i64,
    /// Which of its parts the app has turned on or off, by their names.
    #[serde(default)]
    components: BTreeMap<String, i32>,
    /// The app that installed it.
    #[serde(default)]
    installer: Option<String>,
}

/// A package that can be installed.
#[derive(Debug)]
pub(crate) struct Examined {
    pub(crate) files: AppFiles,
    /// The kind of processor its code is for, if it has any.
    processor: Option<&'static str>,
    certificates: Vec<String>,
    scheme: i32,
}

/// An app that is there to be run.
#[derive(Clone, Debug)]
pub(crate) struct Installed {
    pub(crate) manifest: Manifest,
    pub(crate) resources: Resources,
    pub(crate) application: ApplicationInfo,
    record: Record,
}

/// All apps, by the names of their packages.
#[derive(Debug)]
pub(crate) struct Packages {
    android: PathBuf,
    data: PathBuf,
    installed: BTreeMap<String, Arc<Installed>>,
    permissions: BTreeMap<String, PermissionInfo>,
    /// The user of each package.
    users: BTreeMap<String, u32>,
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as i64)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex(text: &str) -> Vec<u8> {
    let digits = text.as_bytes().chunks(2);
    digits
        .filter_map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

impl Packages {
    /// Finds the apps that come with Android, and those the person installed.
    pub(crate) fn load(android: &Path, data: &Path, device: &Device) -> Result<Self> {
        let mut packages = Self {
            android: android.to_owned(),
            data: data.to_owned(),
            installed: BTreeMap::new(),
            permissions: BTreeMap::new(),
            users: BTreeMap::new(),
        };
        let selection = device.selection();
        let framework = android.join("system").join(FRAMEWORK);
        packages.users = packages.stored(USERS)?;
        let records: BTreeMap<String, Record> = packages.stored(RECORDS)?;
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
        packages.store(USERS, &packages.users)?;
        for (name, record) in records {
            let files = package_files(&packages.data.join(APPS).join(&name));
            match AppFiles::open(&files, &selection, &PROCESSORS) {
                Ok(files) => packages.insert(&files, record),
                Err(error) => tracing::warn!(%error, name, "failed to read installed app"),
            }
        }
        Ok(packages)
    }

    fn stored<T: Default + serde::de::DeserializeOwned>(&self, name: &str) -> Result<T> {
        match fs::read(self.data.join(name)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn save(&self) -> Result<()> {
        let records: BTreeMap<_, _> = self
            .installed
            .iter()
            .filter(|(_, app)| !app.is_system())
            .map(|(name, app)| (name, &app.record))
            .collect();
        self.store(RECORDS, &records)
    }

    fn store(&self, name: &str, value: &impl serde::Serialize) -> Result<()> {
        let path = self.data.join(name);
        let draft = path.with_extension("draft");
        let mut file = fs::File::create(&draft)?;
        file.write_all(&serde_json::to_vec_pretty(value)?)?;
        file.sync_all()?;
        Ok(fs::rename(draft, path)?)
    }

    fn add_system(&mut self, file: &Path, inside: &str, selection: &Selection) -> Result<()> {
        let package = Package::open(file, selection)?;
        let signers = package.signers()?;
        let manifest = package.manifest();
        let user = match manifest.shared_user.as_deref() {
            Some("android.uid.system") => SYSTEM,
            _ if manifest.package == ANDROID => SYSTEM,
            _ => self.user_of(&manifest.package),
        };
        for permission in &manifest.permissions {
            if let Some(name) = &permission.item.name {
                self.permissions
                    .entry(name.clone())
                    .or_insert_with(|| permission.clone());
            }
        }
        let record = Record {
            user,
            certificates: certificates(&signers),
            scheme: signers.first().map_or(0, |signer| signer.scheme),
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
        if processor.is_some() {
            let libraries = format!("{inside}!/lib/{NATIVE_PROCESSOR}");
            application.native_library_dir = Some(libraries);
        }
        let app = Installed {
            manifest: manifest.clone(),
            resources: package.resources().clone(),
            application,
            record,
        };
        self.installed
            .insert(manifest.package.clone(), Arc::new(app));
        Ok(())
    }

    fn insert(&mut self, package: &AppFiles, record: Record) {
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
        };
        self.installed
            .insert(manifest.package.clone(), Arc::new(app));
    }

    /// The user a package has for good, which is a new one for a new package.
    fn user_of(&mut self, package: &str) -> u32 {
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

    /// Finds out whether a package can be installed.
    pub(crate) fn examine(&self, files: &[PathBuf], device: &Device) -> Result<Examined> {
        let package = AppFiles::open(files, &device.selection(), &PROCESSORS)?;
        let signers = package.verify()?;
        let manifest = package.manifest();
        let name = manifest.package.clone();
        if manifest.application.min_sdk > Device::SDK {
            return Err(Error::TooNew(name));
        }
        let processors = package.processors();
        let processor = processor(&package);
        if processor.is_none() && !processors.is_empty() {
            return Err(Error::Processor {
                name,
                processors: Vec::from_iter(processors).join(", "),
            });
        }
        let certificates = certificates(&signers);
        if let Some(before) = self.installed.get(&name)
            && (before.is_system() || before.record.certificates != certificates)
        {
            return Err(Error::OtherSigner(name));
        }
        Ok(Examined {
            files: package,
            processor,
            certificates,
            scheme: signers.first().map_or(0, |signer| signer.scheme),
        })
    }

    /// Installs a package, or updates the app that is there already.
    pub(crate) fn install(
        &mut self,
        files: &[PathBuf],
        device: &Device,
        keeper: &dyn Keeper,
    ) -> Result<Arc<Installed>> {
        let Examined {
            files: mut package,
            processor,
            certificates,
            scheme,
        } = self.examine(files, device)?;
        let manifest = package.manifest().clone();
        let name = manifest.package.clone();
        let before = self.installed.get(&name).cloned();
        let folder = self.data.join(APPS).join(&name);
        let draft = self.data.join(APPS).join(format!("{name}.draft"));
        let _ = fs::remove_dir_all(&draft);
        fs::create_dir_all(&draft)?;
        for (split, file) in package.files() {
            let name = split.map_or_else(|| BASE.to_owned(), split_file);
            fs::copy(file, draft.join(name))?;
        }
        if let Some(processor) = processor {
            extract_libraries(&mut package, processor, &draft)?;
        }
        let _ = fs::remove_dir_all(&folder);
        fs::rename(&draft, &folder)?;
        let user = before
            .as_ref()
            .map_or_else(|| self.user_of(&name), |before| before.record.user);
        let mut granted = before
            .as_ref()
            .map(|before| before.record.granted.clone())
            .unwrap_or_default();
        granted.extend(self.granted_at_once(&manifest));
        let record = Record {
            user,
            certificates,
            scheme,
            granted,
            refusals: before
                .as_ref()
                .map(|before| before.record.refusals.clone())
                .unwrap_or_default(),
            installed_at: before
                .as_ref()
                .map_or_else(now, |before| before.record.installed_at),
            updated_at: now(),
            components: before
                .as_ref()
                .map(|before| before.record.components.clone())
                .unwrap_or_default(),
            installer: before.and_then(|before| before.record.installer.clone()),
        };
        make_folders(keeper, &name, user)?;
        self.insert(&package, record);
        self.save()?;
        Ok(Arc::clone(&self.installed[&name]))
    }

    /// Permissions nobody has to be asked for.
    fn granted_at_once<'a>(&self, manifest: &'a Manifest) -> impl Iterator<Item = String> {
        let requested: Vec<String> = manifest
            .requested_permissions
            .iter()
            .filter(|name| {
                let known = self.permissions.get(*name);
                known.is_some_and(|known| known.protection_level & PROTECTION_MASK == NORMAL)
            })
            .cloned()
            .collect();
        requested.into_iter()
    }

    /// Turns a part of an app on or off, or leaves it to the app again.
    pub(crate) fn enable(&mut self, name: &str, class: &str, setting: i32) -> Result<()> {
        if let Some(app) = self.installed.get_mut(name) {
            let components = &mut Arc::make_mut(app).record.components;
            match setting {
                AS_DECLARED => components.remove(class),
                setting => components.insert(class.to_owned(), setting),
            };
        }
        self.save()
    }

    /// Notes which app installed another one.
    pub(crate) fn set_installer(&mut self, name: &str, installer: &str) -> Result<()> {
        if let Some(app) = self.installed.get_mut(name) {
            Arc::make_mut(app).record.installer = Some(installer.to_owned());
        }
        self.save()
    }

    pub(crate) fn remove(&mut self, name: &str, keeper: &dyn Keeper) -> Result<()> {
        let is_removable = self.installed.get(name).is_some_and(|app| !app.is_system());
        if !is_removable {
            return Err(Error::NotInstalled(name.to_owned()));
        }
        self.installed.remove(name);
        self.save()?;
        let _ = fs::remove_dir_all(self.data.join(APPS).join(name));
        for parent in ["user/0", "user_de/0"] {
            keeper.remove_folder(&format!("/data/{parent}/{name}"))?;
        }
        Ok(())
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

    /// Notes that the person does not want an app to do something.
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
        self.permissions.get(name)
    }

    pub(crate) fn permissions(&self) -> impl Iterator<Item = &PermissionInfo> {
        self.permissions.values()
    }

    pub(crate) fn provider(&self, authority: &str) -> Option<(Arc<Installed>, ProviderInfo)> {
        self.all().find_map(|app| {
            let provider = app.manifest.providers.iter().find(|provider| {
                let authorities = provider.info.authority.as_deref().unwrap_or_default();
                authorities.split(';').any(|known| known == authority)
            })?;
            Some((Arc::clone(app), app.provider(&provider.info)))
        })
    }

    pub(crate) fn android_folder(&self) -> &Path {
        &self.android
    }
}

/// The folders with the apps of the packages Android is made of.
/// Makes the folders an app alone keeps its data in, unless they are there.
pub(crate) fn make_folders(keeper: &dyn Keeper, package: &str, user: u32) -> io::Result<()> {
    ["user/0", "user_de/0"].into_iter().try_for_each(|parent| {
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

fn certificates(signers: &[Signer]) -> Vec<String> {
    signers
        .iter()
        .map(|signer| hex(&signer.certificate))
        .collect()
}

/// What the file of a split is called where the app is installed.
fn split_file(split: &str) -> String {
    format!("{SPLIT_PREFIX}{split}.{PACKAGE_KIND}")
}

/// All packages in the folder of an app.
fn package_files(folder: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    files
        .map(|file| file.path())
        .filter(|file| file.extension().is_some_and(|kind| kind == PACKAGE_KIND))
        .collect()
}

/// The kind of processor an app is run for, if it has code for any.
fn processor(package: &AppFiles) -> Option<&'static str> {
    let known = package.processors();
    PROCESSORS
        .into_iter()
        .find(|processor| known.contains(*processor))
}

fn extract_libraries(package: &mut AppFiles, processor: &str, folder: &Path) -> Result<()> {
    if package.manifest().application.flags & EXTRACTS_LIBRARIES == 0 {
        return Ok(());
    }
    let libraries = folder.join("lib").join(processor);
    fs::create_dir_all(&libraries)?;
    Ok(package.extract_libraries(processor, &libraries)?)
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
    let files: Vec<_> = manifest
        .used_libraries
        .iter()
        .filter(|(library, _)| {
            library.starts_with("org.apache.") || library.starts_with("android.")
        })
        .map(|(library, _)| Some(format!("/system/framework/{library}.jar")))
        .collect();
    application.shared_library_files = (!files.is_empty()).then_some(files);
}

/// The name of an app in the language of the person.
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
    /// The name of the app in the language of the person.
    pub(crate) fn label(&self, device: &Device) -> Option<String> {
        label(&self.application, &self.resources, device)
    }

    /// A text of the app in the language of the person.
    pub(crate) fn text(&self, number: i32, device: &Device) -> Option<String> {
        match self.resources.get(number as u32, &device.selection()) {
            Some(Value::Text(text)) => Some(text.clone()),
            _ => None,
        }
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

    /// Whether an app should tell the person why it needs something before it
    /// asks again.
    pub(crate) fn is_refused(&self, permission: &str) -> bool {
        self.refusals(permission) == 1
    }

    /// Whether asking for something again bothers the person.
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

    pub(crate) fn has_signer_of(&self, other: &Self) -> bool {
        self.record.certificates == other.record.certificates
    }

    pub(crate) fn is_granted(&self, permission: &str) -> bool {
        self.record.granted.contains(permission)
    }

    /// What the app has set for one of its parts.
    pub(crate) fn setting(&self, class: &str) -> i32 {
        let setting = self.record.components.get(class);
        setting.copied().unwrap_or(AS_DECLARED)
    }

    /// Whether a part of the app can be used.
    pub(crate) fn is_enabled(&self, info: &ComponentInfo) -> bool {
        match self.setting(info.item.name.as_deref().unwrap_or_default()) {
            AS_DECLARED => info.is_enabled,
            setting => setting == ENABLED,
        }
    }

    fn component(&self, info: &ComponentInfo) -> ComponentInfo {
        ComponentInfo {
            application: self.application.clone(),
            is_enabled: self.is_enabled(info),
            ..info.clone()
        }
    }

    pub(crate) fn activity(&self, info: &ActivityInfo) -> ActivityInfo {
        ActivityInfo {
            component: self.component(&info.component),
            ..info.clone()
        }
    }

    pub(crate) fn service(&self, info: &ServiceInfo) -> ServiceInfo {
        ServiceInfo {
            component: self.component(&info.component),
            ..info.clone()
        }
    }

    pub(crate) fn provider(&self, info: &ProviderInfo) -> ProviderInfo {
        ProviderInfo {
            component: self.component(&info.component),
            ..info.clone()
        }
    }

    /// What the package manager tells about the app, as far as `flags` ask.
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
        let signatures = || -> Vec<_> {
            let certificates = self.record.certificates.iter();
            certificates
                .map(|certificate| {
                    Some(Signature {
                        certificate: from_hex(certificate),
                    })
                })
                .collect()
        };
        let requested = &manifest.requested_permissions;
        let has_permissions = is_asked(PERMISSIONS) && !requested.is_empty();
        PackageInfo {
            package_name: Some(manifest.package.clone()),
            version_code: manifest.version_code as i32,
            version_code_major: (manifest.version_code >> 32) as i32,
            version_name: manifest.version_name.clone(),
            application: Some(self.application.clone()),
            first_install_time: self.record.installed_at,
            last_update_time: self.record.updated_at,
            activities: all(is_asked(ACTIVITIES), &manifest.activities, |info| {
                self.activity(info)
            }),
            receivers: all(is_asked(RECEIVERS), &manifest.receivers, |info| {
                self.activity(info)
            }),
            services: all(is_asked(SERVICES), &manifest.services, |info| {
                self.service(info)
            }),
            providers: all(is_asked(PROVIDERS), &manifest.providers, |info| {
                self.provider(info)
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
            signatures: is_asked(SIGNATURES).then(signatures),
            signing: is_asked(SIGNING).then(|| SigningInfo {
                signatures: Some(signatures()),
                scheme: self.record.scheme,
                past: None,
            }),
            install_location: -1,
            compile_sdk: self.application.compile_sdk,
            compile_sdk_codename: self.application.compile_sdk_codename.clone(),
            ..PackageInfo::default()
        }
    }
}

/// Whether an app may ask the person for a permission.
pub(crate) fn is_asked_for(permission: &PermissionInfo) -> bool {
    permission.protection_level & PROTECTION_MASK == DANGEROUS
}
