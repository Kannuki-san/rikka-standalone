use std::sync::Arc;
use std::thread;

use rikka_android_binder::Caller;
use rikka_android_session::Question;
use rikka_android_types::{Bundle, Intent, ResultInfo, TransactionItem, Variant};

use crate::System;
use crate::activities::ResultTo;
use crate::activity_task_manager::schedule;
use crate::packages::{Installed, is_asked_for};

pub(crate) const REQUEST_PERMISSIONS: &str = "android.content.pm.action.REQUEST_PERMISSIONS";
const NAMES: &str = "android.content.pm.extra.REQUEST_PERMISSIONS_NAMES";
const RESULTS: &str = "android.content.pm.extra.REQUEST_PERMISSIONS_RESULTS";
const THREAD: &str = "rikka-android-question";
const GRANTED: i32 = 0;
const DENIED: i32 = -1;
const RESULT_OK: i32 = -1;
const RESULT_CANCELED: i32 = 0;

/// What an app needs a page of the settings for, by the action that opens it.
const SPECIAL: [(&str, &str); 6] = [
    (
        "android.settings.action.MANAGE_OVERLAY_PERMISSION",
        "android.permission.SYSTEM_ALERT_WINDOW",
    ),
    (
        "android.settings.action.MANAGE_WRITE_SETTINGS",
        "android.permission.WRITE_SETTINGS",
    ),
    (
        "android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION",
        "android.permission.MANAGE_EXTERNAL_STORAGE",
    ),
    (
        "android.settings.MANAGE_ALL_FILES_ACCESS_PERMISSION",
        "android.permission.MANAGE_EXTERNAL_STORAGE",
    ),
    (
        "android.settings.MANAGE_UNKNOWN_APP_SOURCES",
        "android.permission.REQUEST_INSTALL_PACKAGES",
    ),
    (
        "android.settings.USAGE_ACCESS_SETTINGS",
        "android.permission.PACKAGE_USAGE_STATS",
    ),
];

/// The permission an intent wants the person to give in the settings.
pub(crate) fn special_permission(intent: &Intent) -> Option<&'static str> {
    let action = intent.action.as_deref()?;
    let found = SPECIAL.iter().find(|(known, _)| *known == action);
    found.map(|(_, permission)| *permission)
}

/// Whether the person is asked for a permission in the settings only.
pub(crate) fn is_special(permission: &str) -> bool {
    SPECIAL.iter().any(|(_, known)| *known == permission)
}

impl System {
    /// Asks the person for something apps cannot simply ask for. The app looks
    /// for itself what came of it once it is back.
    pub(crate) fn ask_for_special(
        self: &Arc<Self>,
        permission: &'static str,
        caller: Caller,
        to: Option<ResultTo>,
    ) {
        let system = Arc::clone(self);
        let asked = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                let app = system.packages.lock().of_user(caller.user).next().cloned();
                if let Some(app) = app.filter(|app| !app.is_granted(permission)) {
                    system.ask_person(&app, &[permission.to_owned()]);
                }
                if let Some(to) = to.filter(|to| to.request >= 0) {
                    system.give_result(to, RESULT_CANCELED, None);
                }
            });
        if let Err(error) = asked {
            tracing::error!(%error, "failed to ask for permission");
        }
    }

    /// Asks the person for what an app wants to do, and tells the app.
    pub(crate) fn request_permissions(
        self: &Arc<Self>,
        intent: &Intent,
        caller: Caller,
        to: ResultTo,
    ) {
        let names = match intent.extras.as_ref().and_then(|extras| extras.get(NAMES)) {
            Some(Variant::Texts(names)) => names,
            _ => Vec::new(),
        };
        let system = Arc::clone(self);
        let asked = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                let results = system.ask_for(&names, caller.user);
                let extras = Bundle::new()
                    .with(NAMES, Variant::Texts(names))
                    .with(RESULTS, Variant::Ints(results));
                let mut data = Intent::new(REQUEST_PERMISSIONS);
                data.extras = Some(extras);
                system.give_result(to, RESULT_OK, Some(data));
            });
        if let Err(error) = asked {
            tracing::error!(%error, "failed to ask for permissions");
        }
    }

    /// What becomes of each of the permissions an app wants.
    fn ask_for(&self, names: &[String], user: u32) -> Vec<i32> {
        let Some(app) = self.packages.lock().of_user(user).next().cloned() else {
            return vec![DENIED; names.len()];
        };
        let open: Vec<_> = {
            let packages = self.packages.lock();
            let is_open = |name: &&String| {
                app.manifest.requested_permissions.contains(*name)
                    && !app.is_granted(name)
                    && !app.is_refused_for_good(name)
                    && packages.permission(name).is_some_and(is_asked_for)
            };
            names.iter().filter(is_open).cloned().collect()
        };
        if !open.is_empty() {
            self.ask_person(&app, &open);
        }
        let app = self.packages.lock().get(app.name()).cloned();
        let result = |name| match app.as_ref().is_some_and(|app| app.is_granted(name)) {
            true => GRANTED,
            false => DENIED,
        };
        names.iter().map(|name| result(name)).collect()
    }

    fn ask_person(&self, app: &Installed, open: &[String]) {
        let mut labels: Vec<_> = open
            .iter()
            .map(|name| self.permission_label(name))
            .collect();
        let of_names = labels.clone();
        labels.sort_unstable();
        labels.dedup();
        let label = app.label(&self.device.lock());
        let question = Question::Permissions {
            app: label.unwrap_or_else(|| app.name().to_owned()),
            icon: self.icon_file(app.name()),
            permissions: labels.clone(),
        };
        let over = self.handle_of(app.user());
        let picked = self.desk.ask(&question, over.as_deref());
        let picked: Vec<_> = picked.into_iter().filter_map(|at| labels.get(at)).collect();
        let mut packages = self.packages.lock();
        for (name, label) in open.iter().zip(&of_names) {
            let answered = match picked.contains(&label) {
                true => packages.grant(app.name(), name, true),
                false => packages.refuse(app.name(), name),
            };
            if let Err(error) = answered {
                tracing::error!(%error, "failed to keep what an app may do");
            }
        }
        drop(packages);
        self.sound_permissions_changed();
    }

    /// Hands something to an activity that waits for it.
    pub(crate) fn give_result(&self, to: ResultTo, result: i32, data: Option<Intent>) {
        let state = self.state.lock();
        let Some(activity) = state.tasks.activity(&to.activity) else {
            return;
        };
        let results = TransactionItem::Results {
            activity: to.activity.clone(),
            results: vec![Some(ResultInfo {
                who: to.who,
                request: to.request,
                result,
                data,
                caller: None,
            })],
        };
        schedule(&state, activity, vec![results]);
    }
}
