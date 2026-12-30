use std::io;
use std::path::Path;
use std::sync::Arc;

use rikka_android_binder::{Caller, Reader, Result, Writer};
use rikka_android_interfaces::android::app::usage::IStorageStatsManager;

use crate::System;
use crate::packages::Installed;
use crate::small_services::PERSON;

const NOBODY: i32 = -1;
const NOT_MEASURED: usize = 9;

pub(crate) struct StorageStats(pub(crate) Arc<System>);

fn size_of(folder: &Path) -> io::Result<u64> {
    let mut size = 0;
    for entry in folder.read_dir()? {
        let entry = entry?;
        let about = entry.metadata()?;
        size += match about.is_dir() {
            true => size_of(&entry.path())?,
            false => about.len(),
        };
    }
    Ok(size)
}

impl StorageStats {
    fn write(&self, answer: &mut Writer, apps: &[Arc<Installed>]) {
        let package = match apps {
            [only] => Some(only.name()),
            _ => None,
        };
        let sizes = apps.iter().map(|app| {
            let folder = self.0.app_folder(app.name());
            size_of(&folder).unwrap_or_else(|error| {
                tracing::warn!(%error, package = app.name(), "failed to measure app");
                0
            })
        });
        let code: u64 = sizes.sum();
        answer.optional(Some(code), |answer, code| {
            answer.string8(package);
            answer.i32(PERSON);
            answer.i32(apps.first().map_or(NOBODY, |app| app.user() as i32));
            answer.i64(code as i64);
            (0..NOT_MEASURED).for_each(|_| answer.i64(0));
        });
    }

    fn own_apps(&self, is_meant: impl Fn(&Installed) -> bool) -> Vec<Arc<Installed>> {
        let mut apps = self.0.own_apps();
        apps.retain(|app| is_meant(app));
        apps
    }
}

impl IStorageStatsManager for StorageStats {
    fn get_total_bytes(&self, _: Caller, _: Option<String>, _: Option<String>) -> Result<i64> {
        Ok(self.0.total_space())
    }

    fn get_free_bytes(&self, _: Caller, _: Option<String>, _: Option<String>) -> Result<i64> {
        Ok(self.0.free_space())
    }

    fn query_stats_for_package(
        &self,
        _: Caller,
        data: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        data.optional_string()?;
        let package = data.optional_string()?.unwrap_or_default();
        self.write(answer, &self.own_apps(|app| app.name() == package));
        Ok(())
    }

    fn query_art_managed_stats(
        &self,
        _: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        self.write(answer, &[]);
        Ok(())
    }

    fn query_stats_for_uid(&self, _: Caller, data: &mut Reader, answer: &mut Writer) -> Result<()> {
        data.optional_string()?;
        let user = data.u32()?;
        self.write(answer, &self.own_apps(|app| app.user() == user));
        Ok(())
    }

    fn query_stats_for_user(&self, _: Caller, _: &mut Reader, answer: &mut Writer) -> Result<()> {
        self.write(answer, &self.0.own_apps());
        Ok(())
    }
}
