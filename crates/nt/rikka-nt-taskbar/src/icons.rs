use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rikka_bus::{Bus, Picture};
use rikka_nt_shared::{Mutex, Private};
use rikka_nt_win32k::{
    Point, call_from_taskbar, icon_picture, post_message, process_of_window, watch_window,
};
use rikka_tray::{Press, Pressed, PublishedItem, Publisher, Scroll};

use crate::balloons::Balloons;
use crate::order::{Order, OrderKind};

const WM_CONTEXTMENU: u32 = 0x007b;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_MBUTTONUP: u32 = 0x0208;
const WM_MOUSEWHEEL: u32 = 0x020a;
const SELECTED: u32 = 0x0400;

const VERSION_WITH_MENUS: u32 = 3;
const VERSION_WITH_PLACES: u32 = 4;

const DOUBLE_CLICK: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Name {
    Number(u32, u32),
    Identifier([u8; 16]),
}

impl Name {
    fn of(order: &Order) -> Self {
        match order.identifier {
            Some(identifier) => Self::Identifier(identifier),
            None => Self::Number(order.window, order.number),
        }
    }
}

#[derive(Clone, Debug)]
struct Icon {
    key: u64,
    window: u32,
    number: u32,
    callback: u32,
    version: u32,
    is_hidden: bool,
    tip: String,
    picture: Option<Picture>,
    clicked: Option<Instant>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Listener {
    window: u32,
    number: u32,
    callback: u32,
    version: u32,
}

impl Listener {
    pub(crate) fn tell(self, event: u32, at: Point) {
        if self.callback == 0 {
            return;
        }
        let (wide, long) = if self.version >= VERSION_WITH_PLACES {
            let place = u64::from(at.x as u16) | u64::from(at.y as u16) << 16;
            (place, event & 0xffff | self.number << 16)
        } else {
            (self.number.into(), event)
        };
        post_message(self.window, self.callback, wide, long.into());
    }
}

impl Icon {
    fn listener(&self) -> Listener {
        Listener {
            window: self.window,
            number: self.number,
            callback: self.callback,
            version: self.version,
        }
    }

    fn follow(&mut self, order: &Order) {
        if let Some(callback) = order.callback {
            self.callback = callback;
        }
        if let Some(icon) = order.icon {
            self.picture = icon_picture(icon).map(straight);
        }
        if let Some(tip) = &order.tip {
            self.tip.clone_from(tip);
        }
        if let Some(is_hidden) = order.is_hidden {
            self.is_hidden = is_hidden;
        }
    }

    fn press(&mut self, press: Press) {
        let listener = self.listener();
        let tell_all = |events: &[u32], at: Point| {
            for event in events {
                listener.tell(*event, at);
            }
        };
        let has_menus = self.version >= VERSION_WITH_MENUS;
        match press {
            Press::Activate { at } => {
                let at = call_from_taskbar(self.window, at);
                let is_double = self
                    .clicked
                    .replace(Instant::now())
                    .is_some_and(|before| before.elapsed() < DOUBLE_CLICK);
                if is_double {
                    self.clicked = None;
                    tell_all(&[WM_LBUTTONDBLCLK, WM_LBUTTONUP], at);
                } else {
                    tell_all(&[WM_LBUTTONDOWN, WM_LBUTTONUP], at);
                    if has_menus {
                        listener.tell(SELECTED, at);
                    }
                }
            }
            Press::Secondary { at } => {
                let at = call_from_taskbar(self.window, at);
                tell_all(&[WM_MBUTTONDOWN, WM_MBUTTONUP], at);
            }
            Press::ContextMenu { at } => {
                let at = call_from_taskbar(self.window, at);
                tell_all(&[WM_RBUTTONDOWN, WM_RBUTTONUP], at);
                if has_menus {
                    listener.tell(WM_CONTEXTMENU, at);
                }
            }
            Press::Scroll(Scroll::Vertical(_) | Scroll::Horizontal(_)) => {
                listener.tell(WM_MOUSEWHEEL, Point::default());
            }
        }
    }
}

pub(crate) fn straight(picture: rikka_nt_win32k::Picture) -> Picture {
    let pixels = picture.pixels.iter().flat_map(|pixel| {
        let [blue, green, red, alpha] = pixel.to_le_bytes();
        let full = |channel: u8| match alpha {
            0 => 0,
            alpha => (u32::from(channel) * 255 / u32::from(alpha)).min(255) as u8,
        };
        [full(red), full(green), full(blue), alpha]
    });
    Picture {
        width: picture.width as u32,
        height: picture.height as u32,
        pixels: pixels.collect::<Arc<[u8]>>(),
    }
}

fn program_of(window: u32) -> String {
    let process = process_of_window(window);
    let name = process.and_then(|process| {
        let path = format!("/proc/{process}/comm");
        std::fs::read_to_string(path).ok()
    });
    let name = name.unwrap_or_default();
    let name = name.trim_end();
    name.strip_suffix(".exe").unwrap_or(name).to_owned()
}

type Shared = Arc<Mutex<HashMap<Name, Icon>>>;

#[derive(Debug)]
pub(crate) struct Icons {
    all: Shared,
    publisher: Option<Publisher>,
    balloons: Balloons,
    made: u64,
}

impl Icons {
    pub(crate) fn new() -> Self {
        let all = Shared::default();
        let pressed = all.clone();
        let publisher = {
            let _private = Private::enter();
            Publisher::start(Bus::Session, move |Pressed { key, press }| {
                let _shared = Private::leave();
                let mut icons = pressed.lock();
                if let Some(icon) = icons.values_mut().find(|icon| icon.key == key) {
                    icon.press(press);
                }
            })
        };
        Self {
            all,
            publisher: publisher
                .inspect_err(|error| tracing::warn!("no taskbar to put icons in: {error}"))
                .ok(),
            balloons: Balloons::new(),
            made: 0,
        }
    }

    pub(crate) fn obey(&mut self, order: &Order) -> bool {
        let name = Name::of(order);
        let is_known = self.all.lock().contains_key(&name);
        match order.kind {
            OrderKind::Add if is_known => return false,
            OrderKind::Add => self.add(name, order),
            _ if !is_known => return false,
            OrderKind::Modify => {
                self.change(name, |icon| icon.follow(order));
            }
            OrderKind::Delete => {
                self.remove(name);
                return true;
            }
            OrderKind::SetFocus => return true,
            OrderKind::SetVersion(version) => {
                self.change(name, |icon| icon.version = version);
                return true;
            }
        }
        self.show(name);
        if let Some(balloon) = &order.balloon {
            let icon = self.all.lock().get(&name).cloned();
            if let Some(icon) = icon {
                let program = program_of(icon.window);
                self.balloons
                    .show(icon.key, icon.listener(), program, icon.picture, balloon);
            }
        }
        true
    }

    fn add(&mut self, name: Name, order: &Order) {
        self.made += 1;
        let mut icon = Icon {
            key: self.made,
            window: order.window,
            number: order.number,
            callback: 0,
            version: 0,
            is_hidden: false,
            tip: String::new(),
            picture: None,
            clicked: None,
        };
        icon.follow(order);
        self.all.lock().insert(name, icon);
        watch_window(order.window);
    }

    fn change(&self, name: Name, change: impl FnOnce(&mut Icon)) {
        if let Some(icon) = self.all.lock().get_mut(&name) {
            change(icon);
        }
    }

    fn show(&self, name: Name) {
        let icon = self.all.lock().get(&name).cloned();
        let (Some(icon), Some(publisher)) = (icon, &self.publisher) else {
            return;
        };
        let _private = Private::enter();
        match icon.picture.filter(|_| !icon.is_hidden) {
            Some(picture) => {
                let program = program_of(icon.window);
                let title = if icon.tip.is_empty() {
                    program.clone()
                } else {
                    icon.tip
                };
                publisher.show(
                    icon.key,
                    PublishedItem {
                        name: program,
                        title,
                        picture,
                    },
                );
            }
            None => publisher.remove(icon.key),
        }
    }

    fn remove(&mut self, name: Name) {
        let gone = self.all.lock().remove(&name);
        let Some(icon) = gone else {
            return;
        };
        self.balloons.forget(icon.key);
        if let Some(publisher) = &self.publisher {
            let _private = Private::enter();
            publisher.remove(icon.key);
        }
    }

    pub(crate) fn window_gone(&mut self, window: u32) {
        let names: Vec<_> = {
            let icons = self.all.lock();
            let of_window = icons.iter().filter(|(_, icon)| icon.window == window);
            of_window.map(|(name, _)| *name).collect()
        };
        for name in names {
            self.remove(name);
        }
    }
}
