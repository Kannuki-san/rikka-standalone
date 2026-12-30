use std::path::Path;
use std::sync::Arc;

use rikka_android_binder::{Caller, Reader, Result, Writer};
use rikka_android_interfaces::android::os::storage::IStorageManager;
use rustix::fs::StatVfs;

use crate::System;
use crate::shared_files::APPS;

pub(crate) const SHARED_FOLDER: &str = "/storage/emulated/0";
const PRESENT: i32 = 1;
const VOLUME: &str = "emulated;0";
const DESCRIPTION: &str = "Internal shared storage";
const MOUNTED: &str = "mounted";
const MOUNT_MODE_WRITE: i32 = 3;
const CACHE_QUOTA: i64 = 1 << 30;

pub(crate) struct StorageManager(pub(crate) Arc<System>);

impl System {
    pub(crate) fn free_space(&self) -> i64 {
        self.space(|space| space.f_bavail)
    }

    pub(crate) fn total_space(&self) -> i64 {
        self.space(|space| space.f_blocks)
    }

    fn space(&self, blocks: impl Fn(&StatVfs) -> u64) -> i64 {
        match rustix::fs::statvfs(&self.place.data) {
            Ok(space) => (blocks(&space) * space.f_frsize) as i64,
            Err(error) => {
                tracing::warn!(%error, "failed to ask for space");
                0
            }
        }
    }
}

fn volume(answer: &mut Writer) {
    answer.string8(Some(VOLUME));
    answer.string8(Some(SHARED_FOLDER));
    answer.string8(Some(SHARED_FOLDER));
    answer.string8(Some(DESCRIPTION));
    let (is_primary, is_emulated) = (true, true);
    let (is_removable, is_managed, is_mass_storage) = (false, false, false);
    answer.bool(is_primary);
    answer.bool(is_removable);
    answer.bool(is_emulated);
    answer.bool(is_managed);
    answer.bool(is_mass_storage);
    answer.i64(0);
    answer.optional_string(Some("android.os.UserHandle"));
    answer.i32(0);
    answer.i32(0);
    answer.string8(None);
    answer.string8(Some(MOUNTED));
}

impl IStorageManager for StorageManager {
    fn get_volume_list(&self, _: Caller, _: &mut Reader, answer: &mut Writer) -> Result<()> {
        answer.i32(1);
        answer.i32(PRESENT);
        volume(answer);
        Ok(())
    }

    fn is_ce_storage_unlocked(&self, _: Caller, _: i32) -> Result<bool> {
        Ok(true)
    }

    fn get_external_storage_mount_mode(&self, _: Caller, _: i32, _: Option<String>) -> Result<i32> {
        Ok(MOUNT_MODE_WRITE)
    }

    fn get_cache_quota_bytes(&self, _: Caller, _: Option<String>, _: i32) -> Result<i64> {
        Ok(CACHE_QUOTA)
    }

    fn get_allocatable_bytes(
        &self,
        _: Caller,
        _: Option<String>,
        _: i32,
        _: Option<String>,
    ) -> Result<i64> {
        Ok(self.0.free_space())
    }

    fn mkdirs(&self, caller: Caller, _: Option<String>, path: Option<String>) -> Result<()> {
        let own = self.0.package_of(caller.user);
        let path = path.as_deref().and_then(|path| {
            let path = Path::new(path).strip_prefix(SHARED_FOLDER).ok()?;
            let mut parts = path.iter().map(|part| part.to_str());
            let is_own = parts.next()? == Some(APPS) && parts.nth(1)? == own.as_deref();
            (is_own && !path.iter().any(|part| part == "..")).then_some(path)
        });
        if let Some(path) = path {
            let base = self.0.place.data.join("media/0");
            std::fs::create_dir_all(base.join(path))?;
        }
        Ok(())
    }
}
