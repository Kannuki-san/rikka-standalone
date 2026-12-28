use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

use rikka_android_audio::DesktopSound;
use rikka_android_binder::{Binder, Connection};
use rikka_android_desktop::Desktop;
use rikka_android_interfaces::android::app::job::IJobSchedulerServer;
use rikka_android_interfaces::android::app::{
    IActivityManagerServer, IActivityTaskManagerServer, IAlarmManagerServer,
    INotificationManagerServer,
};
use rikka_android_interfaces::android::content::IClipboardServer;
use rikka_android_interfaces::android::content::pm::IPackageManagerServer;
use rikka_android_interfaces::android::gui::ISurfaceComposerServer;
use rikka_android_interfaces::android::hardware::display::IDisplayManagerServer;
use rikka_android_interfaces::android::hardware::graphics::allocator::IAllocatorServer;
use rikka_android_interfaces::android::hardware::input::IInputManagerServer;
use rikka_android_interfaces::android::media::IAudioServiceServer;
use rikka_android_interfaces::android::media::session::ISessionManagerServer;
use rikka_android_interfaces::android::net::IConnectivityManagerServer;
use rikka_android_interfaces::android::os::IServiceManagerServer;
use rikka_android_interfaces::android::os::storage::IStorageManagerServer;
use rikka_android_interfaces::android::view::IWindowManagerServer;
use rikka_android_interfaces::com::android::internal::view::IInputMethodManagerServer;
use rikka_android_types::{ComponentName, Intent};
use rikka_clipboard::Clipboard;
use rikka_sync::Mutex;

use crate::activities::Tasks;
use crate::activity_manager::ActivityManager;
use crate::activity_task_manager::ActivityTaskManager;
use crate::alarms::{AlarmManager, Alarms};
use crate::allocator::BufferAllocator;
use crate::audio_service::{AudioService, Focus, Volumes};
use crate::clipboard::{ClipboardService, Copied};
use crate::connectivity::{Connectivity, ConnectivityService};
use crate::displays::DisplayManager;
use crate::input_manager::InputManager;
use crate::input_method::{InputMethodManager, Writing};
use crate::jobs::{JobScheduler, Jobs};
use crate::keyboard::Keyboard;
use crate::media_sessions::SessionManager;
use crate::notifications::{NotificationManager, Notifications};
use crate::package_manager::PackageManager;
use crate::packages::{Installed, Packages};
use crate::processes::Processes;
use crate::quiet_services::quiet_services;
use crate::service_manager::{ServiceManager, Services};
use crate::settings::Settings;
use crate::shared_memory::application_shared_memory;
use crate::small_services::small_services;
use crate::storage::StorageManager;
use crate::surfaces::{Composer, LegacyComposer};
use crate::vsync::Vsync;
use crate::windows::WindowManager;
use crate::{Device, Error, Keeper, Result};

const MAIN: &str = "android.intent.action.MAIN";
const LAUNCHER: &str = "android.intent.category.LAUNCHER";
const NEW_TASK: i32 = 0x1000_0000;

/// What the device can do, and in which version.
pub(crate) const FEATURES: [(&str, i32); 28] = [
    ("android.hardware.audio.low_latency", 0),
    ("android.hardware.audio.output", 0),
    ("android.hardware.audio.pro", 0),
    ("android.hardware.ethernet", 0),
    ("android.hardware.faketouch", 0),
    ("android.hardware.faketouch.multitouch.distinct", 0),
    ("android.hardware.gamepad", 0),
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
    pub(crate) services: Services,
    pub(crate) settings: Settings,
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
    pub(crate) focus: Focus,
    pub(crate) volumes: Volumes,
    pub(crate) copied: Mutex<Copied>,
    pub(crate) keyboard: Mutex<Keyboard>,
    pub(crate) writing: Mutex<Writing>,
    pub(crate) vsync: Arc<Vsync>,
    identity: AtomicI32,
}

/// What changes while apps run. Nobody calls an app and waits for it while
/// holding this.
#[derive(Debug, Default)]
pub(crate) struct State {
    pub(crate) processes: Processes,
    pub(crate) tasks: Tasks,
    /// Who hears of changes of the display, by process.
    pub(crate) display_listeners: BTreeMap<i32, Binder>,
    /// Who hears of changes of the devices the person uses, by process.
    pub(crate) device_listeners: BTreeMap<i32, Binder>,
    pub(crate) windows: Vec<crate::windows::Window>,
    pub(crate) surfaces: crate::surfaces::Surfaces,
    pub(crate) completions: crate::completions::Completions,
    /// The tasks that have a window on the desktop.
    pub(crate) opened: BTreeSet<i32>,
    pub(crate) focused_task: Option<i32>,
    pub(crate) focused_window: Option<Binder>,
    pub(crate) gestures: crate::input::Gestures,
    pub(crate) receivers: Vec<crate::broadcasts::Receiver>,
    pub(crate) bindings: Vec<crate::running_services::Binding>,
    pub(crate) running: Vec<crate::running_services::Running>,
    pub(crate) provider_waits: Vec<crate::providers::ProviderWait>,
}

impl System {
    /// Starts all services, which apps find over `connection` from now on.
    pub fn start(
        connection: &Connection,
        place: &Place,
        device: Device,
        desktop: Desktop,
        keeper: impl Keeper,
    ) -> Result<Arc<Self>> {
        let packages = Packages::load(&place.android, &place.data, &device)?;
        let keeper: Arc<dyn Keeper> = Arc::new(keeper);
        let services = Services::new(Arc::clone(&keeper));
        let system = Arc::new(Self {
            place: place.clone(),
            shared_memory: application_shared_memory(&FEATURES, 1.0)?,
            keeper,
            services: services.clone(),
            settings: Settings::new(),
            packages: Mutex::new(packages),
            state: Mutex::default(),
            pending_intents: Default::default(),
            vsync: Vsync::new(device.refresh_rate),
            desktop,
            clipboard: Clipboard::connect()?,
            copied: Mutex::default(),
            focus: Focus::default(),
            volumes: Volumes::default(),
            alarms: Arc::default(),
            jobs: Arc::default(),
            notifications: Mutex::default(),
            connectivity: Mutex::default(),
            keyboard: Mutex::new(Keyboard::load(&place.android)?),
            writing: Mutex::default(),
            device: Mutex::new(device),
            identity: AtomicI32::new(1),
        });
        let named = [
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
        for (name, service) in quiet_services().chain(named) {
            services.add(name, service);
        }
        system
            .state
            .lock()
            .surfaces
            .serve(Composer::client(&system));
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
        system.serve_notifications()?;
        system.watch_network()?;
        Ok(system)
    }

    pub(crate) fn next_identity(&self) -> i32 {
        self.identity.fetch_add(1, Ordering::Relaxed)
    }

    /// Installs a package file, or updates the app in it. Returns the name of
    /// the app's package.
    pub fn install(&self, file: &Path) -> Result<String> {
        let device = self.device.lock().clone();
        let app = self.packages.lock().install(file, &device, &*self.keeper)?;
        self.sound_permissions_changed();
        Ok(app.name().to_owned())
    }

    /// Removes an app and all it has stored.
    pub fn uninstall(&self, package: &str) -> Result<()> {
        self.packages.lock().remove(package, &*self.keeper)?;
        self.sound_permissions_changed();
        Ok(())
    }

    /// Opens an app as its icon would.
    pub fn open(self: &Arc<Self>, package: &str) -> Result<()> {
        let app = self
            .packages
            .lock()
            .get(package)
            .cloned()
            .ok_or_else(|| Error::NotInstalled(package.to_owned()))?;
        let component = launched(&app).ok_or_else(|| Error::NothingToOpen(package.to_owned()))?;
        let mut intent = Intent::new(MAIN).category(LAUNCHER).component(component);
        intent.flags = NEW_TASK;
        self.start_activity(crate::activity_task_manager::Beginning {
            intent,
            caller: None,
            mime_type: None,
            result_to: None,
        })?;
        Ok(())
    }

    /// Whether any app still runs.
    pub fn has_processes(&self) -> bool {
        self.state.lock().processes.all().next().is_some()
    }

    /// Forgets a process that has ended, with all it did.
    pub fn process_ended(self: &Arc<Self>, process: i32) {
        self.services.process_ended(process);
        self.forget_process(process);
    }
}

fn launched(app: &Installed) -> Option<ComponentName> {
    let activities = app.manifest.activities.iter();
    let found = activities
        .filter(|activity| activity.info.component.is_enabled)
        .find(|activity| {
            activity.filters.iter().any(|filter| {
                let has = |texts: &[Option<String>], wanted: &str| {
                    texts.iter().flatten().any(|text| text == wanted)
                };
                has(&filter.actions, MAIN)
                    && has(filter.categories.as_deref().unwrap_or_default(), LAUNCHER)
            })
        })?;
    Some(ComponentName {
        package: app.name().to_owned(),
        class: found.info.component.item.name.clone()?,
    })
}
