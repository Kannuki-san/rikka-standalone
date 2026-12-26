use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use rikka_nt_graphics::Pace;
use rikka_wayland::Display;
use rikka_wayland_client::Route;
use rikka_wayland_client::wl_surface::WlSurface;
use rikka_wayland_client::wp_presentation::WpPresentation;
use rikka_wayland_client::wp_presentation_feedback::{self, WpPresentationFeedback};
use rustix::time::ClockId;

#[derive(Debug)]
pub(super) struct Awaited {
    pub(super) pace: Arc<Pace>,
    pub(super) number: u64,
}

#[derive(Debug)]
pub(super) struct Moments {
    source: Option<WpPresentation>,
    has_same_clock: bool,
    awaited: HashMap<u64, Awaited>,
    last: u64,
}

impl Moments {
    pub(super) fn new(display: &Display, route: &Route) -> Self {
        Self {
            source: display.bind_optional_on(route, 1..=2),
            has_same_clock: false,
            awaited: HashMap::new(),
            last: 0,
        }
    }

    pub(super) fn learn_clock(&mut self, clock: u32) {
        self.has_same_clock = clock == ClockId::Monotonic as u32;
    }

    pub(super) fn are_told(&self) -> bool {
        self.source.is_some()
    }

    pub(super) fn ask(&mut self, surface: &WlSurface, pace: Arc<Pace>, number: u64) {
        if let Some(source) = &self.source {
            self.last += 1;
            source.feedback(surface).set_key(self.last);
            self.awaited.insert(self.last, Awaited { pace, number });
        }
    }

    pub(super) fn told(
        &mut self,
        feedback: &WpPresentationFeedback,
        event: &wp_presentation_feedback::Event,
    ) {
        use wp_presentation_feedback::Event;
        let at = match *event {
            Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                ..
            } => {
                let seconds = u64::from(tv_sec_hi) << 32 | u64::from(tv_sec_lo);
                self.has_same_clock.then(|| Duration::new(seconds, tv_nsec))
            }
            Event::Discarded => None,
            _ => return,
        };
        let key = feedback.key::<u64>();
        if let Some(awaited) = key.and_then(|key| self.awaited.remove(&key)) {
            tracing::trace!(awaited.number, ?at, "frame came on screen");
            awaited.pace.seen(awaited.number, at);
        }
    }
}
