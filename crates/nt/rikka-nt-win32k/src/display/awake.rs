use std::collections::HashMap;

use rikka_wayland::Display;
use rikka_wayland_client::Route;
use rikka_wayland_client::wl_surface::WlSurface;
use rikka_wayland_client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1;
use rikka_wayland_client::zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1;

use super::toplevel::Shown;

#[derive(Debug)]
pub(super) struct Awake {
    manager: Option<ZwpIdleInhibitManagerV1>,
    is_wanted: bool,
    inhibitors: HashMap<u32, ZwpIdleInhibitorV1>,
}

impl Awake {
    pub(super) fn new(display: &Display, route: &Route) -> Self {
        Self {
            manager: display.bind_optional_on(route, 1..=1),
            is_wanted: false,
            inhibitors: HashMap::new(),
        }
    }

    pub(super) fn set_wanted(&mut self, is_wanted: bool, windows: &HashMap<u32, Shown>) {
        self.is_wanted = is_wanted;
        if is_wanted {
            for (window, shown) in windows {
                self.watch(*window, &shown.surface);
            }
        } else {
            for (_, inhibitor) in self.inhibitors.drain() {
                inhibitor.destroy();
            }
        }
    }

    pub(super) fn watch(&mut self, window: u32, surface: &WlSurface) {
        if let Some(manager) = &self.manager
            && self.is_wanted
        {
            let inhibitor = manager.create_inhibitor(surface);
            if let Some(before) = self.inhibitors.insert(window, inhibitor) {
                before.destroy();
            }
        }
    }

    pub(super) fn forget(&mut self, window: u32) {
        if let Some(inhibitor) = self.inhibitors.remove(&window) {
            inhibitor.destroy();
        }
    }
}
