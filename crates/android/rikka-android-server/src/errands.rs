use std::fs;
use std::io;
use std::sync::Arc;

use rikka_android_binder::Caller;
use rikka_android_types::{Bundle, Intent, Uri, Variant};

use crate::System;
use crate::activities::ResultTo;
use crate::installer::{FAILURE, Outcome, SUCCESS};

const PACKAGE_TYPE: &str = "application/vnd.android.package-archive";
const VIEW: &str = "android.intent.action.VIEW";
const INSTALL: &str = "android.intent.action.INSTALL_PACKAGE";
const REMOVES: [&str; 2] = [
    "android.intent.action.DELETE",
    "android.intent.action.UNINSTALL_PACKAGE",
];
const SETTINGS: &str = "android.settings.";
const RESULT: &str = "android.intent.extra.INSTALL_RESULT";
const DONE: i32 = 1;
const FAILED: i32 = -110;
const RESULT_OK: i32 = -1;
const RESULT_CANCELED: i32 = 0;
const FILE: &str = "base.apk";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Errand {
    Install(Uri),
    Remove(String),
}

impl Errand {
    pub(crate) fn of(intent: &Intent, mime_type: Option<&str>) -> Option<Self> {
        let address = intent.data.as_ref()?;
        let action = intent.action.as_deref()?;
        let is_package = mime_type == Some(PACKAGE_TYPE);
        if action == INSTALL || action == VIEW && is_package {
            return Some(Self::Install(address.clone()));
        }
        let package = address.0.strip_prefix("package:")?;
        REMOVES
            .contains(&action)
            .then(|| Self::Remove(package.to_owned()))
    }
}

pub(crate) fn is_for_settings(intent: &Intent) -> bool {
    let action = intent.action.as_deref();
    action.is_some_and(|action| action.starts_with(SETTINGS))
}

impl System {
    pub(crate) fn run_errand(
        self: &Arc<Self>,
        errand: Errand,
        caller: Caller,
        to: Option<ResultTo>,
    ) {
        self.in_background(move |system| {
            let (status, message) = match errand {
                Errand::Remove(package) => system.uninstall_for(&package, caller.user),
                Errand::Install(address) => system
                    .install_from(&address, caller.user)
                    .unwrap_or_else(|error| (FAILURE, error.to_string())),
            };
            tracing::info!(status, message, "ran errand for app");
            let is_done = status == SUCCESS;
            let Some(to) = to.filter(|to| to.request >= 0) else {
                return;
            };
            let result = Variant::Int(if is_done { DONE } else { FAILED });
            let data = Intent {
                extras: Some(Bundle::new().with(RESULT, result)),
                ..Intent::blank()
            };
            let code = if is_done { RESULT_OK } else { RESULT_CANCELED };
            system.give_result(to, code, Some(data));
        });
    }

    fn install_from(self: &Arc<Self>, address: &Uri, user: u32) -> io::Result<Outcome> {
        let session = self.new_session(user, None)?;
        let outcome = self
            .copy_from(address, &session.folder.join(FILE))
            .map(|()| self.finish_session(&session).1);
        fs::remove_dir_all(&session.folder)?;
        outcome
    }
}
