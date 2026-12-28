use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Result};
use rikka_android_interfaces::com::android::internal::app::IAppOpsService;
use rikka_android_types::NotedOperation;

use crate::System;

const ALLOWED: i32 = 0;
const IGNORED: i32 = 1;
const LEGACY_STORAGE: i32 = 87;
/// The first version whose apps only see shared files through Android.
const SCOPED_STORAGE_SDK: i32 = 30;
/// What an app may only do with a permission that is not simply asked for.
const SPECIAL: [(i32, &str); 5] = [
    (23, "android.permission.WRITE_SETTINGS"),
    (24, "android.permission.SYSTEM_ALERT_WINDOW"),
    (43, "android.permission.PACKAGE_USAGE_STATS"),
    (66, "android.permission.REQUEST_INSTALL_PACKAGES"),
    (92, "android.permission.MANAGE_EXTERNAL_STORAGE"),
];

pub(crate) struct AppOps(pub(crate) Arc<System>);

impl AppOps {
    fn mode(&self, operation: i32, user: i32) -> i32 {
        let user = user as u32;
        let is_allowed = match SPECIAL.iter().find(|(known, _)| *known == operation) {
            Some((_, permission)) => self.0.is_permitted(permission, user),
            None if operation == LEGACY_STORAGE => {
                let packages = self.0.packages.lock();
                let mut apps = packages.of_user(user);
                apps.any(|app| app.application.target_sdk < SCOPED_STORAGE_SDK)
            }
            None => true,
        };
        if is_allowed { ALLOWED } else { IGNORED }
    }

    fn note(&self, operation: i32, user: i32) -> Option<NotedOperation> {
        Some(NotedOperation {
            flags: 0,
            mode: self.mode(operation, user),
            operation,
        })
    }
}

impl IAppOpsService for AppOps {
    fn check_operation(
        &self,
        _: Caller,
        operation: i32,
        user: i32,
        _: Option<String>,
    ) -> Result<i32> {
        Ok(self.mode(operation, user))
    }

    fn check_operation_for_device(
        &self,
        _: Caller,
        operation: i32,
        user: i32,
        _: Option<String>,
        _: Option<String>,
        _: i32,
    ) -> Result<i32> {
        Ok(self.mode(operation, user))
    }

    fn check_operation_raw(
        &self,
        _: Caller,
        operation: i32,
        user: i32,
        _: Option<String>,
        _: Option<String>,
    ) -> Result<i32> {
        Ok(self.mode(operation, user))
    }

    fn check_operation_raw_for_device(
        &self,
        _: Caller,
        operation: i32,
        user: i32,
        _: Option<String>,
        _: Option<String>,
        _: i32,
    ) -> Result<i32> {
        Ok(self.mode(operation, user))
    }

    fn check_package(&self, _: Caller, _: i32, _: Option<String>) -> Result<i32> {
        Ok(ALLOWED)
    }

    fn note_operation(
        &self,
        _: Caller,
        operation: i32,
        user: i32,
        _: Option<String>,
        _: Option<String>,
        _: bool,
        _: Option<String>,
        _: bool,
    ) -> Result<Option<NotedOperation>> {
        Ok(self.note(operation, user))
    }

    fn start_operation(
        &self,
        _: Caller,
        _: Option<Binder>,
        operation: i32,
        user: i32,
        _: Option<String>,
        _: Option<String>,
        _: bool,
        _: bool,
        _: Option<String>,
        _: bool,
        _: i32,
        _: i32,
    ) -> Result<Option<NotedOperation>> {
        Ok(self.note(operation, user))
    }
}
