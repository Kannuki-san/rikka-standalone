use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use futures_util::StreamExt as _;
use rikka_android_binder::{Binder, Caller, CharSequence, Reader, Result, Writer};
use rikka_android_interfaces::android::app::{INotificationManager, ITransientNotificationProxy};
use rikka_android_types::{
    Bitmap, Icon, Notification, NotificationChannel, NotificationChannelGroup, ParceledList,
};
use rikka_notify::{Event, Id, Ledger, Notifications as Desk, Timeout, Urgency};
use rikka_sync::Mutex;
use rikka_worker::block_on;

use crate::System;

const SHOW_THREAD: &str = "rikka-android-notifications";
const EVENT_THREAD: &str = "rikka-android-notified";
const TOAST_THREAD: &str = "rikka-android-toast";

const CHANNEL: &str = "android.app.NotificationChannel";
const CHANNEL_GROUP: &str = "android.app.NotificationChannelGroup";
const TITLE: &str = "android.title";
const TEXT: &str = "android.text";
const LONG_TEXT: &str = "android.bigText";

const IS_SUMMARY: i32 = 0x200;
const IS_ONGOING: i32 = 0x2;
const ALERTS_ONCE: i32 = 0x8;
const LOW: i32 = -1;
const USUAL_IMPORTANCE: i32 = 3;

const LONG_TOAST: i32 = 1;
const SHORT_TIME: Duration = Duration::from_secs(2);
const LONG_TIME: Duration = Duration::from_millis(3500);

/// Which notification of an app is meant.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    package: String,
    tag: Option<String>,
    number: i32,
}

/// What the person can do with a notification that is shown.
#[derive(Clone, Debug)]
struct Shown {
    key: Key,
    content: Option<Binder>,
    actions: Vec<Option<Binder>>,
}

#[derive(Debug)]
enum Request {
    Show {
        shown: Box<Shown>,
        notification: Box<rikka_notify::Notification>,
    },
    Withdraw(Key),
}

/// What apps want the person to know.
#[derive(Debug, Default)]
pub(crate) struct Notifications {
    channels: BTreeMap<String, Vec<NotificationChannel>>,
    groups: BTreeMap<String, Vec<NotificationChannelGroup>>,
    requests: Option<Sender<Request>>,
}

fn name_of(name: &Option<rikka_android_types::Name>) -> Option<&str> {
    name.as_ref()?.text.as_deref()
}

fn picture(bitmap: &Bitmap) -> Option<rikka_notify::Icon> {
    let picture = rikka_notify::Picture::rgba(bitmap.width, bitmap.height, bitmap.rgba()?).ok()?;
    Some(picture.into())
}

/// Shows and withdraws in the order apps asked for it.
fn serve(desk: &Desk, shown: &Mutex<Ledger<Shown>>, requests: Receiver<Request>) {
    for request in requests {
        match request {
            Request::Show {
                shown: about,
                notification,
            } => {
                let before = shown.lock().find(|shown| shown.key == about.key);
                let notification = match before {
                    Some(before) => notification.replaces(before),
                    None => *notification,
                };
                match block_on(desk.notify(&notification)) {
                    Ok(id) => shown.lock().record(id, *about),
                    Err(error) => tracing::warn!(%error, "desktop shows no notification"),
                }
            }
            Request::Withdraw(key) => {
                let before = shown.lock().find(|shown| shown.key == key);
                if let Some(id) = before {
                    shown.lock().remove(id);
                    withdraw(desk, id);
                }
            }
        }
    }
}

fn withdraw(desk: &Desk, id: Id) {
    if let Err(error) = block_on(desk.close(id)) {
        tracing::debug!(%error, "notification is gone already");
    }
}

impl System {
    /// Lets the desktop show what apps say from now on.
    pub(crate) fn serve_notifications(self: &Arc<Self>) -> crate::Result<()> {
        let desk = Desk::new();
        let mut events = desk.events();
        let shown = Arc::new(Mutex::new(Ledger::new()));
        let (tell, requests) = channel();
        self.notifications.lock().requests = Some(tell);
        let served = Arc::clone(&shown);
        thread::Builder::new()
            .name(SHOW_THREAD.to_owned())
            .spawn(move || serve(&desk, &served, requests))?;
        let system = Arc::downgrade(self);
        thread::Builder::new()
            .name(EVENT_THREAD.to_owned())
            .spawn(move || {
                while let Some(event) = block_on(events.next()) {
                    hear(&system, &shown, event);
                }
            })?;
        Ok(())
    }

    /// Shows what an app says about a place, which may be a part of an app that
    /// runs in the background.
    pub(crate) fn notify(
        &self,
        package: &str,
        tag: Option<String>,
        number: i32,
        said: &Notification,
    ) {
        if said.flags & IS_SUMMARY != 0 {
            return;
        }
        let device = self.device.lock().clone();
        let (label, own_icon) = {
            let packages = self.packages.lock();
            let app = packages.get(package);
            let label = app.and_then(|app| app.label(&device));
            (
                label.unwrap_or_else(|| package.to_owned()),
                self.icon_file(package),
            )
        };
        let title = said.text(TITLE).or_else(|| said.ticker.clone());
        let body = said
            .text(LONG_TEXT)
            .or_else(|| said.text(TEXT))
            .unwrap_or_default();
        let mut notification =
            rikka_notify::Notification::new(title.unwrap_or_else(|| label.clone()))
                .body(body)
                .app_name(label)
                .resident(said.flags & IS_ONGOING != 0)
                .transient(said.flags & ALERTS_ONCE != 0 && said.priority <= LOW)
                .urgency(match said.priority {
                    ..=LOW => Urgency::Low,
                    _ => Urgency::Normal,
                });
        let bitmap = [&said.large_icon, &said.icon]
            .into_iter()
            .flatten()
            .find_map(|icon| match icon {
                Icon::Bitmap(bitmap) => picture(bitmap),
                _ => None,
            });
        if let Some(icon) = bitmap
            .or_else(|| own_icon.map(|file| rikka_notify::Icon::named(file.to_string_lossy())))
        {
            notification = notification.icon(icon);
        }
        if let Some(category) = &said.category {
            notification = notification.category(category.clone());
        }
        if said.content.is_some() {
            notification = notification.default_action("Open");
        }
        for (index, action) in said.actions.iter().enumerate() {
            let label = action.title.clone().unwrap_or_default();
            notification = notification.action(index.to_string(), label);
        }
        let sender = |target: &Option<rikka_android_types::IntentTarget>| {
            target.as_ref().and_then(|target| target.sender.clone())
        };
        let shown = Shown {
            key: Key {
                package: package.to_owned(),
                tag,
                number,
            },
            content: sender(&said.content),
            actions: said
                .actions
                .iter()
                .map(|action| sender(&action.intent))
                .collect(),
        };
        self.ask_desk(Request::Show {
            shown: Box::new(shown),
            notification: Box::new(notification),
        });
    }

    pub(crate) fn withdraw_notification(&self, package: &str, tag: Option<String>, number: i32) {
        self.ask_desk(Request::Withdraw(Key {
            package: package.to_owned(),
            tag,
            number,
        }));
    }

    fn ask_desk(&self, request: Request) {
        let requests = self.notifications.lock().requests.clone();
        if requests.is_none_or(|requests| requests.send(request).is_err()) {
            tracing::error!("nobody shows notifications");
        }
    }
}

fn hear(system: &Weak<System>, shown: &Mutex<Ledger<Shown>>, event: Event) {
    let Some(system) = system.upgrade() else {
        return;
    };
    let Some(invoked) = shown.lock().settle(event) else {
        return;
    };
    let sender = match invoked.key.parse::<usize>() {
        Ok(index) => invoked.shown.actions.get(index).cloned().flatten(),
        Err(_) => invoked.shown.content,
    };
    if let Some(sender) = sender {
        system.send_pending(&sender, None);
    }
}

pub(crate) struct NotificationManager(pub(crate) Arc<System>);

impl NotificationManager {
    fn add_channels(&self, package: Option<String>, list: Option<ParceledList>) {
        let (Some(package), Some(list)) = (package, list) else {
            return;
        };
        let added = match list.read_items::<NotificationChannel>() {
            Ok(added) => added,
            Err(error) => {
                return tracing::warn!(%error, package, "failed to read kinds of notifications");
            }
        };
        let mut notifications = self.0.notifications.lock();
        let known = notifications.channels.entry(package).or_default();
        for channel in added {
            let identity = name_of(&channel.identity);
            match known
                .iter_mut()
                .find(|known| name_of(&known.identity) == identity)
            {
                Some(known) => {
                    known.name = channel.name;
                    known.description = channel.description;
                    known.group = channel.group;
                }
                None => known.push(channel),
            }
        }
    }

    fn channel(&self, package: &str, identity: &str) -> Option<NotificationChannel> {
        let notifications = self.0.notifications.lock();
        let channels = notifications.channels.get(package)?;
        channels
            .iter()
            .find(|channel| name_of(&channel.identity) == Some(identity))
            .cloned()
    }
}

impl INotificationManager for NotificationManager {
    fn are_notifications_enabled_for_package(
        &self,
        _: Caller,
        _: Option<String>,
        _: i32,
    ) -> Result<bool> {
        Ok(true)
    }

    fn get_package_importance(&self, _: Caller, _: Option<String>) -> Result<i32> {
        Ok(USUAL_IMPORTANCE)
    }

    fn create_notification_channels(
        &self,
        _: Caller,
        package: Option<String>,
        list: Option<ParceledList>,
    ) -> Result<()> {
        self.add_channels(package, list);
        Ok(())
    }

    fn create_notification_channel_groups(
        &self,
        _: Caller,
        package: Option<String>,
        list: Option<ParceledList>,
    ) -> Result<()> {
        let (Some(package), Some(list)) = (package, list) else {
            return Ok(());
        };
        let mut notifications = self.0.notifications.lock();
        let known = notifications.groups.entry(package).or_default();
        for group in list.read_items::<NotificationChannelGroup>()? {
            known.retain(|known| name_of(&known.identity) != name_of(&group.identity));
            known.push(group);
        }
        Ok(())
    }

    fn get_notification_channel(
        &self,
        _: Caller,
        data: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        use rikka_android_binder::Parcelable as _;
        let (_caller, _user) = (data.optional_string()?, data.i32()?);
        let (package, identity) = (data.optional_string()?, data.optional_string()?);
        let found = package
            .zip(identity)
            .and_then(|(package, identity)| self.channel(&package, &identity));
        answer.optional(found, |answer, channel| channel.write(answer));
        Ok(())
    }

    fn get_notification_channels(
        &self,
        _: Caller,
        _: Option<String>,
        package: Option<String>,
        _: i32,
    ) -> Result<Option<ParceledList>> {
        let notifications = self.0.notifications.lock();
        let channels = package.and_then(|package| notifications.channels.get(&package));
        Ok(Some(ParceledList::new(
            CHANNEL,
            channels.into_iter().flatten(),
        )))
    }

    fn get_notification_channel_groups(
        &self,
        _: Caller,
        package: Option<String>,
    ) -> Result<Option<ParceledList>> {
        let notifications = self.0.notifications.lock();
        let groups = package.and_then(|package| notifications.groups.get(&package));
        Ok(Some(ParceledList::new(
            CHANNEL_GROUP,
            groups.into_iter().flatten(),
        )))
    }

    fn delete_notification_channel(
        &self,
        _: Caller,
        package: Option<String>,
        identity: Option<String>,
    ) -> Result<()> {
        let mut notifications = self.0.notifications.lock();
        if let Some(channels) = package.and_then(|package| notifications.channels.get_mut(&package))
        {
            channels.retain(|channel| name_of(&channel.identity) != identity.as_deref());
        }
        Ok(())
    }

    fn enqueue_notification_with_tag(
        &self,
        _: Caller,
        data: &mut Reader,
        _: &mut Writer,
    ) -> Result<()> {
        let (package, _sender) = (data.string()?, data.optional_string()?);
        let (tag, number) = (data.optional_string()?, data.i32()?);
        if let Some(said) = data.optional(Notification::read)? {
            self.0.notify(&package, tag, number, &said);
        }
        Ok(())
    }

    fn cancel_notification_with_tag(
        &self,
        _: Caller,
        package: Option<String>,
        _: Option<String>,
        tag: Option<String>,
        number: i32,
        _: i32,
    ) -> Result<()> {
        if let Some(package) = package {
            self.0.withdraw_notification(&package, tag, number);
        }
        Ok(())
    }

    fn enqueue_text_toast(
        &self,
        _: Caller,
        package: Option<String>,
        _: Option<Binder>,
        text: Option<CharSequence>,
        duration: i32,
        _: bool,
        _: i32,
        _: Option<Binder>,
    ) -> Result<bool> {
        let (Some(package), Some(text)) = (package, text.and_then(|text| text.0)) else {
            return Ok(false);
        };
        let notification = rikka_notify::Notification::new(text)
            .transient(true)
            .urgency(Urgency::Low)
            .timeout(Timeout::After(toast_time(duration)));
        let shown = Shown {
            key: Key {
                package,
                tag: Some(TOAST_THREAD.to_owned()),
                number: 0,
            },
            content: None,
            actions: Vec::new(),
        };
        self.0.ask_desk(Request::Show {
            shown: Box::new(shown),
            notification: Box::new(notification),
        });
        Ok(true)
    }

    fn enqueue_toast(
        &self,
        _: Caller,
        _: Option<String>,
        token: Option<Binder>,
        callback: Option<Binder>,
        duration: i32,
        _: bool,
        _: i32,
    ) -> Result<bool> {
        let Some(callback) = callback.map(ITransientNotificationProxy) else {
            return Ok(false);
        };
        callback.show(&token)?;
        thread::Builder::new()
            .name(TOAST_THREAD.to_owned())
            .spawn(move || {
                thread::sleep(toast_time(duration));
                if let Err(error) = callback.hide() {
                    tracing::debug!(%error, "toast is gone already");
                }
            })?;
        Ok(true)
    }
}

fn toast_time(duration: i32) -> Duration {
    match duration {
        LONG_TOAST => LONG_TIME,
        _ => SHORT_TIME,
    }
}
