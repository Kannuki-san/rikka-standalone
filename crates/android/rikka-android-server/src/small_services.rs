use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, ParcelFile, Reader, Result, Writer};
use rikka_android_interfaces::android::app::{
    ILocaleManager, ILocaleManagerServer, IUiModeManager, IUiModeManagerServer,
};
use rikka_android_interfaces::android::content::rollback::{
    IRollbackManager, IRollbackManagerServer,
};
use rikka_android_interfaces::android::media::metrics::{
    IMediaMetricsManager, IMediaMetricsManagerServer,
};
use rikka_android_interfaces::android::os::{
    IDeviceIdentifiersPolicyService, IDeviceIdentifiersPolicyServiceServer, IDeviceIdleController,
    IDeviceIdleControllerServer, IPermissionController, IPermissionControllerServer, IPowerManager,
    IPowerManagerServer, IThermalService, IThermalServiceServer, IUserManager, IUserManagerServer,
    IVibratorManagerService, IVibratorManagerServiceServer,
};
use rikka_android_interfaces::android::permission::{IPermissionManager, IPermissionManagerServer};
use rikka_android_interfaces::android::system::suspend::{
    ISystemSuspend, ISystemSuspendServer, WakeLockType,
};
use rikka_android_interfaces::android::view::accessibility::{
    IAccessibilityManager, IAccessibilityManagerServer,
};
use rikka_android_interfaces::android::view::{IGraphicsStats, IGraphicsStatsServer};
use rikka_android_interfaces::android::webkit::{
    IWebViewUpdateService, IWebViewUpdateServiceServer,
};
use rikka_android_interfaces::com::android::internal::compat::{
    IPlatformCompat, IPlatformCompatServer,
};
use rikka_android_types::{
    Bundle, LocaleList, PackageInfo, ParceledList, PermissionInfo, WebViewProviderResponse,
};
use rustix::fs::MemfdFlags;

use crate::packages::is_asked_for;
use crate::quiet_services::quiet;
use crate::{Device, System};

const WEB_VIEW: &str = "com.android.webview";
const GRANTED: i32 = 0;
const DENIED: i32 = -1;
pub(crate) const PERSON: i32 = 0;
const UNKNOWN: &str = "unknown";

pub(crate) fn small_services(system: &Arc<System>) -> [(&'static str, Binder); 17] {
    let shared = || Shared(Arc::clone(system));
    [
        (
            "accessibility",
            Binder::new(IAccessibilityManagerServer(shared())),
        ),
        (
            "device_identifiers",
            Binder::new(IDeviceIdentifiersPolicyServiceServer(shared())),
        ),
        (
            "deviceidle",
            Binder::new(IDeviceIdleControllerServer(shared())),
        ),
        ("graphicsstats", Binder::new(IGraphicsStatsServer(shared()))),
        ("locale", Binder::new(ILocaleManagerServer(shared()))),
        (
            "media_metrics",
            Binder::new(IMediaMetricsManagerServer(shared())),
        ),
        (
            "permission",
            Binder::new(IPermissionControllerServer(shared())),
        ),
        (
            "permissionmgr",
            Binder::new(IPermissionManagerServer(shared())),
        ),
        (
            "platform_compat",
            Binder::new(IPlatformCompatServer(shared())),
        ),
        ("power", Binder::new(IPowerManagerServer(shared()))),
        ("rollback", Binder::new(IRollbackManagerServer(shared()))),
        (
            "android.system.suspend.ISystemSuspend/default",
            Binder::new(ISystemSuspendServer(shared())),
        ),
        (
            "thermalservice",
            Binder::new(IThermalServiceServer(shared())),
        ),
        ("uimode", Binder::new(IUiModeManagerServer(shared()))),
        ("user", Binder::new(IUserManagerServer(shared()))),
        (
            "vibrator_manager",
            Binder::new(IVibratorManagerServiceServer(shared())),
        ),
        (
            "webviewupdate",
            Binder::new(IWebViewUpdateServiceServer(shared())),
        ),
    ]
}

struct Shared(Arc<System>);

impl IAccessibilityManager for Shared {}

impl Shared {
    fn web_view(&self) -> Option<PackageInfo> {
        const SIGNATURES: i64 = 1 << 6;
        const SHARED_LIBRARIES: i64 = 1 << 10;
        let packages = self.0.packages.lock();
        let app = packages.get(WEB_VIEW)?;
        Some(app.package_info(SIGNATURES | SHARED_LIBRARIES))
    }
}

impl IWebViewUpdateService for Shared {
    fn wait_for_and_get_provider(&self, _: Caller) -> Result<Option<WebViewProviderResponse>> {
        const FOUND: i32 = 0;
        const NOT_FOUND: i32 = 4;
        let package = self.web_view();
        let status = if package.is_some() { FOUND } else { NOT_FOUND };
        Ok(Some(WebViewProviderResponse { package, status }))
    }

    fn get_current_web_view_package_name(&self, _: Caller) -> Result<Option<String>> {
        Ok(self.web_view().and_then(|package| package.package_name))
    }

    fn get_current_web_view_package(&self, _: Caller) -> Result<Option<PackageInfo>> {
        Ok(self.web_view())
    }
}

impl IDeviceIdleController for Shared {
    fn is_power_save_whitelist_app(&self, _: Caller, _: Option<String>) -> Result<bool> {
        Ok(true)
    }

    fn is_power_save_whitelist_except_idle_app(
        &self,
        _: Caller,
        _: Option<String>,
    ) -> Result<bool> {
        Ok(true)
    }
}

impl IDeviceIdentifiersPolicyService for Shared {
    fn get_serial(&self, _: Caller) -> Result<Option<String>> {
        Ok(Some(UNKNOWN.to_owned()))
    }

    fn get_serial_for_package(
        &self,
        caller: Caller,
        _: Option<String>,
        _: Option<String>,
    ) -> Result<Option<String>> {
        self.get_serial(caller)
    }
}

impl IRollbackManager for Shared {
    fn get_available_rollbacks(&self, _: Caller) -> Result<Option<ParceledList>> {
        Ok(Some(ParceledList::empty()))
    }

    fn get_recently_committed_rollbacks(&self, _: Caller) -> Result<Option<ParceledList>> {
        Ok(Some(ParceledList::empty()))
    }
}

impl IVibratorManagerService for Shared {}

impl IPlatformCompat for Shared {
    fn is_change_enabled_by_package_name(
        &self,
        _: Caller,
        change: i64,
        package: Option<String>,
        _: i32,
    ) -> Result<bool> {
        let packages = self.0.packages.lock();
        let app = package.and_then(|package| packages.get(&package));
        let target = app.map_or(Device::SDK, |app| app.application.target_sdk);
        Ok(self.0.changes.is_enabled(change, target))
    }

    fn is_change_enabled_by_uid(&self, _: Caller, change: i64, user: i32) -> Result<bool> {
        let packages = self.0.packages.lock();
        let targets = packages
            .of_user(user as u32)
            .map(|app| app.application.target_sdk);
        let target = targets.max().unwrap_or(Device::SDK);
        Ok(self.0.changes.is_enabled(change, target))
    }
}

impl ILocaleManager for Shared {
    fn get_application_locales(
        &self,
        _: Caller,
        _: Option<String>,
        _: i32,
    ) -> Result<Option<LocaleList>> {
        Ok(Some(LocaleList::default()))
    }

    fn get_system_locales(&self, _: Caller) -> Result<Option<LocaleList>> {
        let device = self.0.device.lock();
        Ok(device.configuration(device.width, device.height).locales)
    }
}

impl IMediaMetricsManager for Shared {
    fn get_playback_session_id(&self, _: Caller, _: i32) -> Result<Option<String>> {
        self.0.session_name()
    }

    fn get_recording_session_id(&self, _: Caller, _: i32) -> Result<Option<String>> {
        self.0.session_name()
    }

    fn get_transcoding_session_id(&self, _: Caller, _: i32) -> Result<Option<String>> {
        self.0.session_name()
    }

    fn get_editing_session_id(&self, _: Caller, _: i32) -> Result<Option<String>> {
        self.0.session_name()
    }

    fn get_bundle_session_id(&self, _: Caller, _: i32) -> Result<Option<String>> {
        self.0.session_name()
    }
}

impl System {
    fn session_name(&self) -> Result<Option<String>> {
        Ok(Some(format!("rikka-{}", self.next_identity())))
    }
}

impl IPermissionController for Shared {
    fn check_permission(
        &self,
        _: Caller,
        permission: Option<String>,
        _: i32,
        user: i32,
    ) -> Result<bool> {
        Ok(permission.is_some_and(|permission| self.0.is_permitted(&permission, user as u32)))
    }

    fn get_packages_for_uid(&self, _: Caller, user: i32) -> Result<Vec<String>> {
        Ok(self.0.packages_of(user as u32))
    }

    fn is_runtime_permission(&self, _: Caller, permission: Option<String>) -> Result<bool> {
        let packages = self.0.packages.lock();
        let known = permission.and_then(|permission| packages.permission(&permission));
        Ok(known.is_some_and(is_asked_for))
    }

    fn get_package_uid(&self, _: Caller, name: Option<String>, _: i32) -> Result<i32> {
        const NOBODY: i32 = -1;
        let packages = self.0.packages.lock();
        let app = name.and_then(|name| packages.get(&name));
        Ok(app.map_or(NOBODY, |app| app.user() as i32))
    }
}

impl IPermissionManager for Shared {
    fn get_split_permissions(&self, _: Caller, _: &mut Reader, answer: &mut Writer) -> Result<()> {
        answer.list(&self.0.split_permissions, |answer, split| {
            answer.optional(Some(split), |answer, split| split.write(answer));
        });
        Ok(())
    }

    fn check_permission(
        &self,
        _: Caller,
        package: Option<String>,
        permission: Option<String>,
        _: Option<String>,
        _: i32,
    ) -> Result<i32> {
        let packages = self.0.packages.lock();
        let app = package.and_then(|package| packages.get(&package));
        let is_granted = app
            .zip(permission)
            .is_some_and(|(app, permission)| app.is_granted(&permission));
        Ok(if is_granted { GRANTED } else { DENIED })
    }

    fn check_uid_permission(
        &self,
        _: Caller,
        user: i32,
        permission: Option<String>,
        _: i32,
    ) -> Result<i32> {
        let is_granted =
            permission.is_some_and(|permission| self.0.is_permitted(&permission, user as u32));
        Ok(if is_granted { GRANTED } else { DENIED })
    }

    fn get_permission_request_state(
        &self,
        _: Caller,
        package: Option<String>,
        permission: Option<String>,
        _: i32,
    ) -> Result<i32> {
        const HAS_IT: i32 = 0;
        const MAY_ASK: i32 = 1;
        const MAY_NOT_ASK: i32 = 2;
        let packages = self.0.packages.lock();
        let app = package.and_then(|package| packages.get(&package));
        let (Some(app), Some(permission)) = (app, permission) else {
            return Ok(MAY_NOT_ASK);
        };
        let is_known = packages.permission(&permission).is_some_and(is_asked_for);
        let is_wanted = app.manifest.requested_permissions.contains(&permission);
        Ok(match app.is_granted(&permission) {
            true => HAS_IT,
            false if is_known && is_wanted && !app.is_refused_for_good(&permission) => MAY_ASK,
            false => MAY_NOT_ASK,
        })
    }

    fn get_permission_info(
        &self,
        _: Caller,
        name: Option<String>,
        _: Option<String>,
        _: i32,
    ) -> Result<Option<PermissionInfo>> {
        let packages = self.0.packages.lock();
        Ok(name.and_then(|name| packages.permission(&name).cloned()))
    }

    fn should_show_request_permission_rationale(
        &self,
        _: Caller,
        package: Option<String>,
        permission: Option<String>,
        _: i32,
        _: i32,
    ) -> Result<bool> {
        let packages = self.0.packages.lock();
        let app = package.and_then(|package| packages.get(&package));
        Ok(app
            .zip(permission)
            .is_some_and(|(app, permission)| app.is_refused(&permission)))
    }
}

impl IPowerManager for Shared {
    fn is_interactive(&self, _: Caller) -> Result<bool> {
        Ok(true)
    }

    fn is_display_interactive(&self, _: Caller, _: i32) -> Result<bool> {
        Ok(true)
    }
}

impl ISystemSuspend for Shared {
    const INTERFACE_VERSION: i32 = 1;

    fn acquire_wake_lock(
        &self,
        _: Caller,
        _: WakeLockType,
        _: Option<String>,
    ) -> Result<Option<Binder>> {
        Ok(Some(quiet("android.system.suspend.IWakeLock")))
    }
}

impl IGraphicsStats for Shared {
    fn request_buffer_for_process(
        &self,
        _: Caller,
        _: Option<String>,
        _: Option<Binder>,
    ) -> Result<Option<ParcelFile>> {
        const LEN: u64 = 64 * 1024;
        let notes = rustix::fs::memfd_create("graphics-stats", MemfdFlags::CLOEXEC)
            .map_err(std::io::Error::from)?;
        rustix::fs::ftruncate(&notes, LEN).map_err(std::io::Error::from)?;
        Ok(Some(ParcelFile(notes)))
    }
}

impl IThermalService for Shared {
    fn register_thermal_event_listener_with_type(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: i32,
    ) -> Result<bool> {
        Ok(true)
    }

    fn register_thermal_event_listener(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(true)
    }

    fn unregister_thermal_event_listener(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(true)
    }

    fn register_thermal_status_listener(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(true)
    }

    fn unregister_thermal_status_listener(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(true)
    }

    fn register_thermal_headroom_listener(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(true)
    }

    fn unregister_thermal_headroom_listener(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(true)
    }
}

impl IUiModeManager for Shared {
    fn get_current_mode_type(&self, _: Caller, _: i32) -> Result<i32> {
        const NORMAL: i32 = 1;
        Ok(NORMAL)
    }

    fn get_night_mode(&self, _: Caller, _: i32) -> Result<i32> {
        const NO: i32 = 1;
        const YES: i32 = 2;
        Ok(if self.0.device.lock().is_night {
            YES
        } else {
            NO
        })
    }
}

impl IUserManager for Shared {
    fn is_user_unlocked(&self, _: Caller, _: i32) -> Result<bool> {
        Ok(true)
    }

    fn is_user_running(&self, _: Caller, _: i32) -> Result<bool> {
        Ok(true)
    }

    fn is_user_unlocking_or_unlocked(&self, _: Caller, _: i32) -> Result<bool> {
        Ok(true)
    }

    fn get_user_serial_number(&self, _: Caller, user: i32) -> Result<i32> {
        Ok(user)
    }

    fn get_user_handle(&self, _: Caller, serial: i32) -> Result<i32> {
        Ok(serial)
    }

    fn is_same_profile_group(&self, _: Caller, one: i32, other: i32) -> Result<bool> {
        Ok(one == other)
    }

    fn get_profile_ids(&self, _: Caller, user: i32, _: bool) -> Result<Vec<i32>> {
        Ok(vec![user])
    }

    fn get_user_restrictions(&self, _: Caller, _: i32) -> Result<Option<Bundle>> {
        Ok(Some(Bundle::new()))
    }

    fn get_application_restrictions(&self, _: Caller, _: Option<String>) -> Result<Option<Bundle>> {
        Ok(Some(Bundle::new()))
    }

    fn get_application_restrictions_for_user(
        &self,
        _: Caller,
        _: Option<String>,
        _: i32,
    ) -> Result<Option<Bundle>> {
        Ok(Some(Bundle::new()))
    }

    fn get_user_properties_copy(
        &self,
        _: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        const PRESENT: i32 = 1;
        const ALL_ARE_SET: i64 = u32::MAX as i64;
        const USUAL: i32 = 0;
        const PROPERTIES: usize = 19;
        answer.i32(PRESENT);
        answer.i64(ALL_ARE_SET);
        (0..PROPERTIES).for_each(|_| answer.i32(USUAL));
        Ok(())
    }

    fn get_user_info(&self, _: Caller, data: &mut Reader, answer: &mut Writer) -> Result<()> {
        write_person(answer, data.i32()?);
        Ok(())
    }

    fn get_users(&self, _: Caller, _: &mut Reader, answer: &mut Writer) -> Result<()> {
        answer.i32(1);
        write_person(answer, PERSON);
        Ok(())
    }

    fn get_profiles(&self, _: Caller, data: &mut Reader, answer: &mut Writer) -> Result<()> {
        answer.i32(1);
        write_person(answer, data.i32()?);
        Ok(())
    }
}

fn write_person(answer: &mut Writer, user: i32) {
    const PRESENT: i32 = 1;
    const OWNER: i32 = 0x413;
    const NOBODY: i32 = -10_000;
    answer.i32(PRESENT);
    answer.i32(user);
    answer.string8(Some("Rikka"));
    answer.string8(None);
    answer.i32(OWNER);
    answer.string8(Some("android.os.usertype.full.SYSTEM"));
    answer.i32(user);
    (0..2).for_each(|_| answer.i64(0));
    answer.string8(None);
    (0..2).for_each(|_| answer.bool(false));
    answer.i32(NOBODY);
    answer.bool(false);
    answer.i32(NOBODY);
    answer.i32(0);
}
