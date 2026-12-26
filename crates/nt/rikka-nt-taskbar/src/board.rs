use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::Builder;

use futures_util::StreamExt as _;
use rikka_notify::{CloseReason, Event, Id, Notification, Notifications};
use rikka_nt_shared::{Mutex, Private, spawn};

/// What became of a notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    Shown,
    /// Somebody chose one of its actions.
    Chosen(String),
    TimedOut,
    Dismissed,
    /// The desktop shows no notifications.
    Failed,
}

#[derive(Debug)]
enum Command {
    Show(u64, Box<Notification>),
    Hide(u64),
}

/// Shows notifications, each in place of the last of its number.
#[derive(Debug)]
pub struct Board {
    commands: Option<Sender<Command>>,
}

type Tell = Arc<dyn Fn(u64, Told) + Send + Sync>;
type Shown = Arc<Mutex<HashMap<Id, u64>>>;

impl Board {
    /// `tell` hears what becomes of them, on a thread of its own.
    pub fn new(tell: impl Fn(u64, Told) + Send + Sync + 'static) -> Self {
        let _private = Private::enter();
        let (commands, received) = channel();
        let tell: Tell = Arc::new(tell);
        let serve = move || {
            let _private = Private::enter();
            serve(&received, &tell);
        };
        let started = spawn(Builder::new().name("rikka-nt-notices".to_owned()), serve);
        if let Err(error) = &started {
            tracing::warn!("cannot show notifications: {error}");
        }
        Self {
            commands: started.is_ok().then_some(commands),
        }
    }

    pub fn show(&self, key: u64, notification: Notification) {
        self.send(Command::Show(key, Box::new(notification)));
    }

    pub fn hide(&self, key: u64) {
        self.send(Command::Hide(key));
    }

    fn send(&self, command: Command) {
        let _private = Private::enter();
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }
}

fn serve(commands: &Receiver<Command>, tell: &Tell) {
    let notifications = Notifications::new();
    let shown = Shown::default();
    let (told, known, events) = (tell.clone(), shown.clone(), notifications.events());
    let listen = move || {
        let _private = Private::enter();
        zbus::block_on(events.for_each(|event| {
            hear(&known, &told, &event);
            std::future::ready(())
        }));
    };
    let listening = Builder::new().name("rikka-nt-notice-events".to_owned());
    if let Err(error) = spawn(listening, listen) {
        tracing::warn!("cannot hear of notifications: {error}");
    }
    let id_of = |key: u64| {
        let shown = shown.lock();
        let mut entries = shown.iter();
        entries.find(|(_, known)| **known == key).map(|(id, _)| *id)
    };
    while let Ok(command) = commands.recv() {
        match command {
            Command::Hide(key) => {
                if let Some(id) = id_of(key)
                    && let Err(error) = zbus::block_on(notifications.close(id))
                {
                    tracing::debug!("failed to close notification: {error}");
                }
            }
            Command::Show(key, notification) => {
                let notification = match id_of(key) {
                    Some(id) => notification.replaces(id),
                    None => *notification,
                };
                match zbus::block_on(notifications.notify(&notification)) {
                    Ok(id) => {
                        shown.lock().insert(id, key);
                        tell(key, Told::Shown);
                    }
                    Err(error) => {
                        tracing::warn!("failed to show notification: {error}");
                        tell(key, Told::Failed);
                    }
                }
            }
        }
    }
}

fn hear(shown: &Shown, tell: &Tell, event: &Event) {
    let key = shown.lock().get(&event.id()).copied();
    let Some(key) = key else {
        return;
    };
    let told = match event {
        Event::ActionInvoked { key, .. } => Told::Chosen(key.clone()),
        Event::ActivationToken { .. } => return,
        Event::Closed { id, reason } => {
            shown.lock().remove(id);
            match reason {
                CloseReason::Expired => Told::TimedOut,
                _ => Told::Dismissed,
            }
        }
    };
    tell(key, told);
}
