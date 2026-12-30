use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, OnceLock};
use std::{fs, io};

use rikka_android_audio::DesktopSound;
use rikka_android_binder::{Binder, Connection};
use rikka_android_desktop::Desktop;
use rikka_android_files::Folders;
use rikka_android_interfaces::android::accounts::IAccountManagerServer;
use rikka_android_interfaces::android::app::IUriGrantsManagerServer;
use rikka_android_interfaces::android::app::job::IJobSchedulerServer;
use rikka_android_interfaces::android::app::usage::IStorageStatsManagerServer;
use rikka_android_interfaces::android::app::{
    IActivityManagerServer, IActivityTaskManagerServer, IAlarmManagerServer,
    INotificationManagerServer,
};
use rikka_android_interfaces::android::content::pm::IPackageManagerServer;
use rikka_android_interfaces::android::content::{IClipboardServer, IContentServiceServer};
use rikka_android_interfaces::android::gui::ISurfaceComposerServer;
use rikka_android_interfaces::android::hardware::display::IDisplayManagerServer;
use rikka_android_interfaces::android::hardware::graphics::allocator::IAllocatorServer;
use rikka_android_interfaces::android::hardware::input::IInputManagerServer;
use rikka_android_interfaces::android::media::IAudioServiceServer;
use rikka_android_interfaces::android::media::session::ISessionManagerServer;
use rikka_android_interfaces::android::net::IConnectivityManagerServer;
use rikka_android_interfaces::android::os::IBatteryPropertiesRegistrarServer;
use rikka_android_interfaces::android::os::IServiceManagerServer;
use rikka_android_interfaces::android::os::storage::IStorageManagerServer;
use rikka_android_interfaces::android::view::IWindowManagerServer;
use rikka_android_interfaces::com::android::internal::app::IAppOpsServiceServer;
use rikka_android_interfaces::com::android::internal::view::IInputMethodManagerServer;
use rikka_android_keystore::Keystore;
use rikka_clipboard::Clipboard;
use rikka_sync::{Condvar, Mutex};
use tempfile::TempDir;

use crate::accounts::{AccountManager, Accounts};
use crate::activities::Tasks;
use crate::activity_manager::ActivityManager;
use crate::activity_task_manager::ActivityTaskManager;
use crate::alarms::{AlarmManager, Alarms};
use crate::allocator::BufferAllocator;
use crate::app_ops::AppOps;
use crate::attesting::KeyOwners;
use crate::audio_service::{AudioService, Focus, Volumes};
use crate::battery::{BatteryProperties, Power};
use crate::clipboard::{ClipboardService, Copied};
use crate::compat::Changes;
use crate::connectivity::{Connectivity, ConnectivityService};
use crate::deadlines::Deadlines;
use crate::displays::DisplayManager;
use crate::documents::Documents;
use crate::gamepads::Gamepads;
use crate::icons::AppsListener;
use crate::input_manager::InputManager;
use crate::input_method::{InputMethodManager, Writing};
use crate::input_way::Answers;
use crate::installer::Installations;
use crate::jobs::{JobScheduler, Jobs};
use crate::keyboard::Keyboard;
use crate::lifetimes::Lifetimes;
use crate::media_sessions::SessionManager;
use crate::media_store::MediaWatch;
use crate::notifications::{NotificationManager, Notifications};
use crate::observers::{ContentService, Observers};
use crate::package_manager::PackageManager;
use crate::packages::Packages;
use crate::processes::Processes;
use crate::quiet_services::quiet_services;
use crate::sensors::Sensors;
use crate::service_manager::{ServiceManager, Services};
use crate::settings::Settings;
use crate::shared_memory::application_shared_memory;
use crate::small_services::small_services;
use crate::split_permissions::SplitPermission;
use crate::storage::StorageManager;
use crate::storage_stats::StorageStats;
use crate::surfaces::{Composer, LegacyComposer};
use crate::syncs::Syncs;
use crate::uri_grants::{UriGrants, UriGrantsManager};
use crate::vsync::Vsync;
use crate::windows::WindowManager;
use crate::{Desk, Device, Keeper, Result};

const KEYSTORE: &str = "android.system.keystore2.IKeystoreService/default";
const KEYS: &str = "misc/keystore";
const SETTINGS: &str = "system/settings.json";
const ACCOUNTS: &str = "system/accounts.json";
const JOBS: &str = "system/jobs.json";
const SYNCS: &str = "system/syncs.json";
const GRANTS: &str = "system/uri_grants.json";
const DOCUMENTS: &str = "system/documents.json";
const WORK: &str = "system/work";

pub(crate) const FEATURES: [(&str, i32); 29] = [
    ("android.hardware.audio.low_latency", 0),
    ("android.hardware.audio.output", 0),
    ("android.hardware.audio.pro", 0),
    ("android.hardware.ethernet", 0),
    ("android.hardware.faketouch", 0),
    ("android.hardware.faketouch.multitouch.distinct", 0),
    ("android.hardware.gamepad", 0),
    ("android.hardware.keystore.app_attest_key", 400),
    ("android.hardware.microphone", 0),
    ("android.hardware.ram.normal", 0),
    ("android.hardware.screen.landscape", 0),
    ("android.hardware.screen.portrait", 0),
    ("android.hardware.touchscreen", 0),
    ("android.hardware.touchscreen.multitouch", 0),
    ("android.hardware.touchscreen.multitouch.distinct", 0),
    ("android.hardware.touchscreen.multitouch.jazzhand", 0),
    ("android.hardware.type.pc", 0),
    ("android.hardware.vulkan.compute", 0),
    ("android.hardware.vulkan.level", 1),
    ("android.hardware.vulkan.version", 0x0040_3000),
    ("android.hardware.wifi", 0),
    ("android.software.activities_on_secondary_displays", 0),
    ("android.software.app_widgets", 0),
    ("android.software.freeform_window_management", 0),
    ("android.software.input_methods", 0),
    ("android.software.opengles.deqp.level", 0x07e9_0301),
    ("android.software.vulkan.deqp.level", 0x07e9_0301),
    ("android.software.webview", 0),
    ("android.software.midi", 0),
];

/// Where Android and its data lie, as the services see them.
#[derive(Clone, Debug)]
pub struct Place {
    /// The folder with the partitions of Android.
    pub android: PathBuf,
    /// The folder apps know as `/data`.
    pub data: PathBuf,
}

/// All services, and what they know about the apps.
#[derive(Debug)]
pub struct System {
    pub(crate) place: Place,
    pub(crate) device: Mutex<Device>,
    pub(crate) keeper: Arc<dyn Keeper>,
    pub(crate) desk: Arc<dyn Desk>,
    pub(crate) changes: Changes,
    pub(crate) split_permissions: Vec<SplitPermission>,
    pub(crate) lifetimes: Arc<Lifetimes>,
    pub(crate) observers: Observers,
    pub(crate) installations: Arc<Installations>,
    pub(crate) drawing: Mutex<Option<i32>>,
    pub(crate) apps_listener: AppsListener,
    pub(crate) services: Services,
    pub(crate) settings: Settings,
    pub(crate) uri_grants: Mutex<UriGrants>,
    pub(crate) documents: Documents,
    pub(crate) shared_folders: OnceLock<Folders>,
    pub(crate) packages: Mutex<Packages>,
    pub(crate) state: Mutex<State>,
    pub(crate) pending_intents: crate::pending_intents::PendingIntents,
    pub(crate) shared_memory: OwnedFd,
    pub(crate) desktop: Desktop,
    pub(crate) clipboard: Clipboard,
    pub(crate) connectivity: Mutex<Connectivity>,
    pub(crate) notifications: Mutex<Notifications>,
    pub(crate) alarms: Arc<Alarms>,
    pub(crate) jobs: Arc<Jobs>,
    pub(crate) accounts: Accounts,
    pub(crate) gamepads: Arc<Gamepads>,
    pub(crate) power: Mutex<Power>,
    pub(crate) answers: Arc<Answers>,
    pub(crate) syncs: Arc<Syncs>,
    pub(crate) focus: Focus,
    pub(crate) volumes: Volumes,
    pub(crate) keys: Keystore,
    pub(crate) media: Mutex<Option<MediaWatch>>,
    pub(crate) copied: Mutex<Copied>,
    pub(crate) keyboard: Mutex<Keyboard>,
    pub(crate) writing: Mutex<Writing>,
    pub(crate) vsync: Arc<Vsync>,
    pub(crate) deadlines: Arc<Deadlines>,
    pub(crate) providers_changed: Condvar,
    identity: AtomicI32,
}

#[derive(Debug, Default)]
pub(crate) struct State {
    pub(crate) processes: Processes,
    pub(crate) tasks: Tasks,
    pub(crate) display_listeners: BTreeMap<i32, Binder>,
    pub(crate) device_listeners: BTreeMap<i32, Binder>,
    pub(crate) windows: Vec<crate::windows::Window>,
    pub(crate) surfaces: crate::surfaces::Surfaces,
    pub(crate) completions: crate::completions::Completions,
    pub(crate) opened: BTreeSet<i32>,
    pub(crate) is_by_keys: bool,
    pub(crate) focused_task: Option<i32>,
    pub(crate) focused_window: Option<Binder>,
    pub(crate) gestures: crate::input::Gestures,
    pub(crate) receivers: Vec<crate::broadcasts::Receiver>,
    pub(crate) bindings: Vec<crate::running_services::Binding>,
    pub(crate) running: Vec<crate::running_services::Running>,
    pub(crate) provider_uses: Vec<crate::providers::ProviderUse>,
    pub(crate) waiting_broadcasts: Vec<crate::broadcasts::Waiting>,
}

impl System {
    /// Starts all services, which apps find over `connection` from now on.
    pub fn start(
        connection: &Connection,
        place: &Place,
        device: Device,
        desktop: Desktop,
        keeper: impl Keeper,
        desk: impl Desk,
    ) -> Result<Arc<Self>> {
        begin_work_anew(&place.data.join(WORK))?;
        let packages = Packages::load(&place.android, &place.data, &device)?;
        let keeper: Arc<dyn Keeper> = Arc::new(keeper);
        let services = Services::new(Arc::clone(&keeper));
        let system = Arc::new(Self {
            place: place.clone(),
            shared_memory: application_shared_memory(&FEATURES, 1.0)?,
            keeper,
            desk: Arc::new(desk),
            changes: Changes::load(&place.android),
            split_permissions: SplitPermission::load(&place.android)?,
            lifetimes: Arc::default(),
            observers: Observers::default(),
            installations: Arc::default(),
            drawing: Mutex::default(),
            apps_listener: AppsListener::default(),
            services: services.clone(),
            settings: Settings::load(place.data.join(SETTINGS))?,
            uri_grants: Mutex::new(UriGrants::load(place.data.join(GRANTS))?),
            documents: Documents::load(place.data.join(DOCUMENTS))?,
            shared_folders: OnceLock::new(),
            packages: Mutex::new(packages),
            state: Mutex::default(),
            pending_intents: Default::default(),
            vsync: Vsync::new(device.refresh_rate),
            deadlines: Arc::default(),
            providers_changed: Condvar::default(),
            desktop,
            clipboard: Clipboard::connect()?,
            copied: Mutex::default(),
            focus: Focus::default(),
            volumes: Volumes::default(),
            keys: Keystore::new(&place.data.join(KEYS)),
            media: Mutex::default(),
            alarms: Arc::default(),
            jobs: Arc::new(Jobs::load(place.data.join(JOBS))?),
            gamepads: Arc::new(Gamepads::new()?),
            power: Mutex::default(),
            answers: Arc::new(Answers::new()?),
            accounts: Accounts::load(place.data.join(ACCOUNTS))?,
            syncs: Arc::new(Syncs::load(place.data.join(SYNCS))?),
            notifications: Mutex::default(),
            connectivity: Mutex::default(),
            keyboard: Mutex::new(Keyboard::load(&place.android)?),
            writing: Mutex::default(),
            device: Mutex::new(device),
            identity: AtomicI32::new(1),
        });
        let named = [
            (
                "account",
                Binder::new(IAccountManagerServer(AccountManager(Arc::clone(&system)))),
            ),
            (
                "activity",
                Binder::new(IActivityManagerServer(ActivityManager(Arc::clone(&system)))),
            ),
            (
                "activity_task",
                Binder::new(IActivityTaskManagerServer(ActivityTaskManager(Arc::clone(
                    &system,
                )))),
            ),
            (
                "batteryproperties",
                Binder::new(IBatteryPropertiesRegistrarServer(BatteryProperties(
                    Arc::clone(&system),
                ))),
            ),
            (
                "display",
                Binder::new(IDisplayManagerServer(DisplayManager(Arc::clone(&system)))),
            ),
            (
                "SurfaceFlinger",
                Binder::new(LegacyComposer(Arc::clone(&system))),
            ),
            (
                "SurfaceFlingerAIDL",
                Binder::new(ISurfaceComposerServer(Composer(Arc::clone(&system)))),
            ),
            (
                "window",
                Binder::new(IWindowManagerServer(WindowManager(Arc::clone(&system)))),
            ),
            (
                "android.hardware.graphics.allocator.IAllocator/default",
                Binder::new(IAllocatorServer(BufferAllocator(Arc::clone(
                    system.desktop.allocator(),
                )))),
            ),
            (
                "connectivity",
                Binder::new(IConnectivityManagerServer(ConnectivityService(Arc::clone(
                    &system,
                )))),
            ),
            (
                "alarm",
                Binder::new(IAlarmManagerServer(AlarmManager(Arc::clone(&system)))),
            ),
            (
                "jobscheduler",
                Binder::new(IJobSchedulerServer(JobScheduler(Arc::clone(&system)))),
            ),
            (
                "audio",
                Binder::new(IAudioServiceServer(AudioService(Arc::clone(&system)))),
            ),
            (
                "appops",
                Binder::new(IAppOpsServiceServer(AppOps(Arc::clone(&system)))),
            ),
            (
                "content",
                Binder::new(IContentServiceServer(ContentService(Arc::clone(&system)))),
            ),
            (
                "clipboard",
                Binder::new(IClipboardServer(ClipboardService(Arc::clone(&system)))),
            ),
            (
                "input",
                Binder::new(IInputManagerServer(InputManager(Arc::clone(&system)))),
            ),
            (
                "input_method",
                Binder::new(IInputMethodManagerServer(InputMethodManager(Arc::clone(
                    &system,
                )))),
            ),
            (
                "media_session",
                Binder::new(ISessionManagerServer(SessionManager(Arc::clone(&system)))),
            ),
            (
                "mount",
                Binder::new(IStorageManagerServer(StorageManager(Arc::clone(&system)))),
            ),
            (
                "notification",
                Binder::new(INotificationManagerServer(NotificationManager(Arc::clone(
                    &system,
                )))),
            ),
            (
                "package",
                Binder::new(IPackageManagerServer(PackageManager(Arc::clone(&system)))),
            ),
        ];
        let named = named.into_iter().chain(small_services(&system));
        services.add(KEYSTORE, system.keys.service(KeyOwners::new(&system)?));
        services.add("sensorservice", Binder::new(Sensors));
        let storage_stats = StorageStats(Arc::clone(&system));
        let storage_stats = Binder::new(IStorageStatsManagerServer(storage_stats));
        services.add("storagestats", storage_stats);
        let grants = UriGrantsManager(Arc::clone(&system));
        services.add("uri_grants", Binder::new(IUriGrantsManagerServer(grants)));
        for (name, service) in quiet_services().chain(named) {
            services.add(name, service);
        }
        system
            .state
            .lock()
            .surfaces
            .serve(Composer::client(&system));
        let software = services.clone();
        let codecs = rikka_android_codecs::store(
            move || software.wait_for(rikka_android_codecs::SOFTWARE_SERVICE),
            BufferAllocator(Arc::clone(system.desktop.allocator())),
        );
        services.add(rikka_android_codecs::SERVICE, codecs);
        for (name, service) in rikka_android_audio::services(DesktopSound::default()) {
            services.add(name, service);
        }
        connection.manage(IServiceManagerServer(ServiceManager {
            services,
            system: Arc::downgrade(&system),
        }))?;
        connection.serve()?;
        let told = Arc::downgrade(&system);
        system.vsync.start(move || {
            if let Some(system) = told.upgrade() {
                system.tell_completions();
            }
        })?;
        system.watch_clipboard()?;
        system.serve_alarms()?;
        system.serve_jobs()?;
        system.serve_syncs()?;
        system.serve_gamepads()?;
        system.serve_answers()?;
        system.serve_battery()?;
        system.serve_lifetimes()?;
        system.serve_deadlines()?;
        system.serve_notifications()?;
        system.watch_network()?;
        Ok(system)
    }

    pub(crate) fn work_folder(&self) -> io::Result<TempDir> {
        tempfile::tempdir_in(self.place.data.join(WORK))
    }

    pub(crate) fn next_identity(&self) -> i32 {
        self.identity.fetch_add(1, Ordering::Relaxed)
    }

    /// Forgets a process that has ended, with all it did.
    pub fn process_ended(self: &Arc<Self>, process: i32) {
        self.services.process_ended(process);
        self.icons_drawn(process);
        self.media_ended(process);
        self.forget_process(process);
        self.lifetimes.look_again();
    }
}

fn begin_work_anew(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    fs::create_dir_all(folder)
}
