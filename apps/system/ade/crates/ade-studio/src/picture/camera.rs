use std::cell::Cell;
use std::rc::Rc;

use rikka_types::{Point, Size};
use rikka_ui::{Observed, Observers};
use rikka_widgets::PanZoom;

const LEAST: f32 = 0.02;
const MOST: f32 = 64.0;
const MARGIN: f32 = 24.0;

/// Where the person looks at the picture from.
#[derive(Clone, Debug)]
pub(crate) struct Camera(Rc<Inner>);

#[derive(Debug)]
struct Inner {
    pan_zoom: Cell<PanZoom>,
    observers: Observers,
}

impl Default for Camera {
    fn default() -> Camera {
        Camera(Rc::new(Inner {
            pan_zoom: Cell::new(PanZoom::new(LEAST, MOST).margin(MARGIN)),
            observers: Observers::new(),
        }))
    }
}

impl Camera {
    pub(crate) fn read(&self) -> PanZoom {
        self.0.observers.read();
        self.0.pan_zoom.get()
    }

    fn change(&self, change: impl FnOnce(&mut PanZoom) -> bool) {
        let mut pan_zoom = self.0.pan_zoom.get();
        if change(&mut pan_zoom) {
            self.0.pan_zoom.set(pan_zoom);
            self.0.observers.changed();
        }
    }

    pub(crate) fn meet(&self, view: Size) {
        self.change(|pan_zoom| pan_zoom.meet(view));
    }

    pub(crate) fn show(&self, extent: Size) {
        self.change(|pan_zoom| pan_zoom.show(extent));
    }

    pub(crate) fn fit(&self) {
        self.change(PanZoom::fit);
    }

    pub(crate) fn pan(&self, by: Point) {
        self.change(|pan_zoom| pan_zoom.pan(by));
    }

    pub(crate) fn magnify(&self, factor: f32, at: Point) {
        self.change(|pan_zoom| pan_zoom.zoom_by(factor, Some(at)));
    }
}

impl Observed for Camera {
    fn observers(&self) -> &Observers {
        &self.0.observers
    }
}
