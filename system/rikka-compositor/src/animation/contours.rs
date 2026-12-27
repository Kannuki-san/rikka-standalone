use std::time::{Duration, Instant};

use rikka_animation::{Curve, Motion, Property};
use rikka_compositor_desktop::WindowId;
use slotmap::SecondaryMap;

use super::stepper::Stepper;
use super::track::Track;
use crate::render::Contour;

const RESHAPING: Curve = Motion::Standard.curve(Property::Spatial);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShownContour {
    pub(crate) contour: Contour,
    pub(crate) settled: bool,
}

#[derive(Debug)]
struct ContourTracks {
    rounding: Track,
    relief: Track,
}

impl ContourTracks {
    fn at(contour: Contour) -> Self {
        Self {
            rounding: Track::new(contour.rounding, RESHAPING),
            relief: Track::new(contour.relief, RESHAPING),
        }
    }

    fn follow(&mut self, target: Contour, animate: bool) {
        for (track, target) in [
            (&mut self.rounding, target.rounding),
            (&mut self.relief, target.relief),
        ] {
            if track.target() == target {
                continue;
            }
            match animate {
                true => track.aim(target, RESHAPING),
                false => track.snap(target),
            }
        }
    }

    fn step(&mut self, elapsed: Duration) {
        self.rounding.step(elapsed);
        self.relief.step(elapsed);
    }

    fn contour(&self) -> Contour {
        Contour {
            rounding: self.rounding.value(),
            relief: self.relief.value(),
        }
    }

    fn is_resting(&self) -> bool {
        self.rounding.is_resting() && self.relief.is_resting()
    }
}

#[derive(Debug, Default)]
pub(crate) struct Contours {
    tracks: SecondaryMap<WindowId, ContourTracks>,
    stepper: Stepper,
}

impl Contours {
    pub(crate) fn advance(&mut self, now: Instant) {
        let elapsed = self.stepper.step(now);
        for tracks in self.tracks.values_mut() {
            tracks.step(elapsed);
        }
    }

    pub(crate) fn follow(
        &mut self,
        window: WindowId,
        target: Contour,
        animate: bool,
    ) -> ShownContour {
        let Some(entry) = self.tracks.entry(window) else {
            return ShownContour {
                contour: target,
                settled: true,
            };
        };
        let tracks = entry.or_insert_with(|| ContourTracks::at(target));
        tracks.follow(target, animate);
        ShownContour {
            contour: tracks.contour(),
            settled: tracks.is_resting(),
        }
    }

    pub(crate) fn current(&self, window: WindowId) -> Option<Contour> {
        self.tracks.get(window).map(ContourTracks::contour)
    }

    pub(crate) fn forget(&mut self, window: WindowId) {
        self.tracks.remove(window);
    }
}
