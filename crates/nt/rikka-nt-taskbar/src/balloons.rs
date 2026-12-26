use std::collections::HashMap;
use std::sync::Arc;

use rikka_bus::Picture;
use rikka_notify::{Notification, Urgency};
use rikka_nt_shared::{Mutex, Private};
use rikka_nt_win32k::{Point, icon_picture};

use crate::board::{Board, Told};
use crate::icons::{Listener, straight};
use crate::order::{Balloon, Severity};

const SHOWN: u32 = 0x0402;
const HIDDEN: u32 = 0x0403;
const TIMED_OUT: u32 = 0x0404;
const CLICKED: u32 = 0x0405;

#[derive(Debug)]
pub(crate) struct Balloons {
    board: Board,
    listeners: Arc<Mutex<HashMap<u64, Listener>>>,
}

impl Balloons {
    pub(crate) fn new() -> Self {
        let listeners = Arc::<Mutex<HashMap<u64, Listener>>>::default();
        let known = listeners.clone();
        let tell = move |key: u64, told: Told| {
            let listener = known.lock().get(&key).copied();
            let event = match told {
                Told::Shown => SHOWN,
                Told::Chosen(_) => CLICKED,
                Told::TimedOut => TIMED_OUT,
                Told::Dismissed | Told::Failed => HIDDEN,
            };
            if let Some(listener) = listener {
                listener.tell(event, Point::default());
            }
        };
        Self {
            board: Board::new(tell),
            listeners,
        }
    }

    pub(crate) fn show(
        &self,
        key: u64,
        listener: Listener,
        program: String,
        picture: Option<Picture>,
        balloon: &Balloon,
    ) {
        if balloon.text.is_empty() {
            self.board.hide(key);
            return;
        }
        self.listeners.lock().insert(key, listener);
        let own = balloon.icon.and_then(icon_picture).map(straight);
        let _private = Private::enter();
        let summary = if balloon.title.is_empty() {
            program.clone()
        } else {
            balloon.title.clone()
        };
        let mut notification = Notification::new(summary)
            .app_name(program)
            .body(balloon.text.clone())
            .default_action(String::new())
            .urgency(match balloon.severity {
                Severity::Error => Urgency::Critical,
                _ => Urgency::Normal,
            });
        if let Some(picture) = own.or(picture)
            && let Ok(picture) =
                rikka_notify::Picture::rgba(picture.width, picture.height, picture.pixels)
        {
            notification = notification.icon(picture);
        }
        self.board.show(key, notification);
    }

    pub(crate) fn forget(&self, key: u64) {
        self.board.hide(key);
        self.listeners.lock().remove(&key);
    }
}
