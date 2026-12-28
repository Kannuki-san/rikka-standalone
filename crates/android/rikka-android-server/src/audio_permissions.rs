use std::collections::BTreeMap;

use rikka_android_binder::{Binder, Result};
use rikka_android_interfaces::android::media::IAudioPolicyServiceProxy;
use rikka_android_interfaces::com::android::media::permission::uid_package_state::PackageState;
use rikka_android_interfaces::com::android::media::permission::{
    INativePermissionControllerProxy, PermissionEnum, UidPackageState,
};
use rikka_android_root::SYSTEM;

use crate::System;
use crate::audio_service::POLICY;

/// What the sound server wants to know who may do, in its own order.
const PERMISSIONS: [&str; 18] = [
    "RECORD_AUDIO",
    "MODIFY_AUDIO_ROUTING",
    "MODIFY_AUDIO_SETTINGS",
    "MODIFY_PHONE_STATE",
    "MODIFY_DEFAULT_AUDIO_EFFECTS",
    "WRITE_SECURE_SETTINGS",
    "CALL_AUDIO_INTERCEPTION",
    "ACCESS_ULTRASOUND",
    "CAPTURE_AUDIO_OUTPUT",
    "CAPTURE_MEDIA_OUTPUT",
    "CAPTURE_AUDIO_HOTWORD",
    "CAPTURE_TUNER_AUDIO_INPUT",
    "CAPTURE_VOICE_COMMUNICATION_OUTPUT",
    "BLUETOOTH_CONNECT",
    "BYPASS_CONCURRENT_RECORD_AUDIO_RESTRICTION",
    "MODIFY_AUDIO_SETTINGS_PRIVILEGED",
    "SCHEDULE_EXACT_ALARM",
    "USE_EXACT_ALARM",
];

impl System {
    /// Tells the sound server, if it runs, which apps there are now and what
    /// they may do.
    pub(crate) fn sound_permissions_changed(&self) {
        if let Some(policy) = self.services.running(POLICY)
            && let Err(error) = self.share_sound_permissions(&policy)
        {
            tracing::warn!(%error, "sound server does not know what apps may do");
        }
    }

    pub(crate) fn share_sound_permissions(&self, policy: &Binder) -> Result<()> {
        let policy = IAudioPolicyServiceProxy(policy.clone());
        let Some(controller) = policy.get_permission_controller()? else {
            return Ok(());
        };
        let controller = INativePermissionControllerProxy(controller);
        let (states, granted) = self.sound_permissions();
        controller.populate_packages_for_uids(&states)?;
        for (number, users) in granted.iter().enumerate() {
            controller.populate_permission_state(&PermissionEnum(number as _), users)?;
        }
        Ok(())
    }

    /// The packages of each user, and the users with each permission.
    fn sound_permissions(&self) -> (Vec<UidPackageState>, [Vec<i32>; PERMISSIONS.len()]) {
        let packages = self.packages.lock();
        let mut states: BTreeMap<u32, Vec<PackageState>> = BTreeMap::new();
        let mut granted = [const { Vec::new() }; PERMISSIONS.len()];
        for app in packages.all() {
            let user = app.user();
            states.entry(user).or_default().push(PackageState {
                package_name: Some(app.name().to_owned()),
                target_sdk: app.application.target_sdk,
                is_playback_capture_allowed: true,
                ..PackageState::default()
            });
            for (users, permission) in granted.iter_mut().zip(PERMISSIONS) {
                let may =
                    user == SYSTEM || app.is_granted(&format!("android.permission.{permission}"));
                if may && !users.contains(&(user as i32)) {
                    users.push(user as i32);
                }
            }
        }
        let states = states
            .into_iter()
            .map(|(user, package_states)| UidPackageState {
                uid: user as i32,
                package_states,
            });
        (states.collect(), granted)
    }
}
