use std::time::Instant;

use rikka_drag::{DragEvent, DragHost as _};
use rikka_types::Point;
use rikka_ui::{DragEnd, DragWindow, Event};
use rikka_wayland::Host;

use crate::tasks::{LoopEvent, LoopProxy, WindowId};
use crate::wayland::hosting::Windows;

#[derive(Debug, Default)]
pub(crate) struct Dragging {
    drag: rikka_drag::Dragging<WindowId>,
    carrying: Carrying,
}

#[derive(Debug, Default)]
struct Carrying {
    within: Option<bool>,
    opening: Option<Point>,
    following: Option<Following>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Following {
    Opened(WindowId),
    Returned(WindowId),
    Origin,
}

impl Following {
    fn detached(self) -> Option<WindowId> {
        match self {
            Self::Opened(window) | Self::Returned(window) => Some(window),
            Self::Origin => None,
        }
    }
}

impl Dragging {
    pub(crate) fn open(host: &Host, proxy: LoopProxy) -> Dragging {
        let sink = move |event: DragEvent| {
            let _ = proxy.send_event(LoopEvent::Drag(Box::new(event)));
        };
        Dragging {
            drag: rikka_drag::Dragging::open(host, sink),
            carrying: Carrying::default(),
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        self.drag.is_active()
    }

    pub(crate) fn begin_from(&mut self, windows: &mut Windows<'_>, id: WindowId) {
        if let Some(start) = windows.ui(id).and_then(|ui| ui.take_drag_start()) {
            if !self.drag.is_active() {
                self.carrying = Carrying::default();
            }
            self.drag.begin(windows, id, start);
        }
        if let Some(request) = windows.ui(id).and_then(|ui| ui.take_drag_window()) {
            self.carry_window(windows, id, request);
        }
    }

    pub(crate) fn handle_event(&mut self, windows: &mut Windows<'_>, event: DragEvent) {
        if event.crosses() && self.drag.is_active() {
            self.carrying.within.get_or_insert(true);
        }
        let end = event.end();
        if let Some(end) = end {
            self.let_go(windows, end);
        }
        self.drag.handle_event(windows, event);
        if end.is_some() {
            self.carrying = Carrying::default();
        }
    }

    pub(crate) fn settle_within(&mut self, windows: &mut Windows<'_>) {
        let within = self.drag.is_hovering();
        let Some(origin) = self
            .drag
            .origin()
            .filter(|_| self.drag.is_unannounced() && self.drag.moves_windows())
        else {
            return;
        };
        if self.carrying.within.is_none_or(|was| was == within) {
            return;
        }
        self.carrying.within = Some(within);
        if within && let Some(Following::Opened(detached)) = self.carrying.following {
            self.carrying.following = Some(Following::Returned(detached));
            windows.dispatch_event(detached, Event::DragReclaimed);
        }
        windows.dispatch_event(origin, Event::DragWithin(within));
        self.begin_from(windows, origin);
    }

    pub(crate) fn opened(&mut self, windows: &mut Windows<'_>, id: WindowId) {
        if !self.drag.is_active() {
            return;
        }
        let Some(grip) = self.carrying.opening.take() else {
            return;
        };
        if self.attach(windows, id, grip) {
            self.carrying.following = Some(Following::Opened(id));
            windows.withhold(id, true);
        }
    }

    pub(crate) fn cancel(&self) {
        self.drag.cancel();
    }

    pub(crate) fn window_gone(&mut self, id: WindowId) {
        if self.carrying.following.and_then(Following::detached) == Some(id) {
            self.carrying.following = None;
        }
        self.drag.surface_gone(id);
    }

    pub(crate) fn paint_ghost(&mut self, windows: &mut Windows<'_>) -> Option<Instant> {
        self.drag.paint_ghost(windows)
    }

    pub(crate) fn release(&mut self) {
        *self = Dragging::default();
    }

    fn carry_window(&mut self, windows: &Windows<'_>, id: WindowId, request: DragWindow) {
        if !self.drag.moves_windows() || self.carrying.following.is_some() {
            return;
        }
        match request {
            DragWindow::Opening { grip } => self.carrying.opening = Some(grip),
            DragWindow::This { grip } => {
                if self.drag.origin() == Some(id) && self.attach(windows, id, grip) {
                    self.carrying.following = Some(Following::Origin);
                    self.drag.hide_ghost();
                }
            }
        }
    }

    fn let_go(&self, windows: &mut Windows<'_>, end: DragEnd) {
        let following = self.carrying.following;
        let Some(detached) = following.and_then(Following::detached) else {
            return;
        };
        if end == DragEnd::Aborted && following == Some(Following::Opened(detached)) {
            windows.dispatch_event(detached, Event::DragReclaimed);
        }
        if !windows.closes(detached) {
            windows.withhold(detached, false);
        }
    }

    fn attach(&self, windows: &Windows<'_>, id: WindowId, grip: Point) -> bool {
        windows
            .hosting
            .get(&id)
            .is_some_and(|hosted| self.drag.attach(hosted.state.toplevel.xdg_toplevel(), grip))
    }
}
