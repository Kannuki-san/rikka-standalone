use rikka_input::{ScrollPhase, ScrollSource};
use rikka_types::SCROLL_LINE;
use rikka_ui::{
    Action, Align, Element, Event, EventCtx, IntoHandler, Layout, Style, Styled, View, Widget,
};

const SWIPE: f32 = 1.0;

#[must_use]
pub struct Stepping {
    child: Option<Element>,
    on_step: Action<(i32,)>,
    style: Style,
}

/// Turns scrolling over `child` into whole steps, positive towards the end: one for each notch of
/// a wheel, and one for each swipe on a touchpad however far it goes.
pub fn stepping(child: impl View) -> Stepping {
    Stepping {
        child: Some(child.build()),
        on_step: Action::default(),
        style: Style::default(),
    }
}

impl Stepping {
    pub fn on_step<Marker>(mut self, handler: impl IntoHandler<(i32,), (), Marker>) -> Self {
        self.on_step = Action::new(handler);
        self
    }
}

#[derive(Debug, Default)]
#[doc(hidden)]
pub struct SteppingState {
    travel: f32,
    stepped: bool,
}

impl SteppingState {
    fn wheel(&mut self, notches: f32) -> i32 {
        if self.travel * notches < 0.0 {
            self.travel = 0.0;
        }
        self.travel += notches;
        let steps = self.travel.trunc();
        self.travel -= steps;
        steps as i32
    }

    fn swipe(&mut self, phase: ScrollPhase, lines: f32) -> i32 {
        if phase == ScrollPhase::Began {
            *self = SteppingState::default();
        }
        self.travel += lines;
        let step = match !self.stepped && self.travel.abs() >= SWIPE {
            true => self.travel.signum() as i32,
            false => 0,
        };
        self.stepped |= step != 0;
        if phase == ScrollPhase::Ended {
            *self = SteppingState::default();
        }
        step
    }
}

impl Widget for Stepping {
    type State = SteppingState;

    fn layout(&self) -> Layout {
        Layout::column()
            .align_items(Align::Stretch)
            .with(&self.style)
    }

    fn event(&self, state: &mut SteppingState, event: &Event, ctx: &mut EventCtx<'_>) {
        let Event::Scroll { delta, source, .. } = event else {
            return;
        };
        if !self.on_step.is_set() {
            return;
        }
        ctx.set_handled();
        let lines = delta.along() / SCROLL_LINE;
        let steps = match source {
            ScrollSource::Wheel => state.wheel(lines),
            ScrollSource::Continuous(phase) => state.swipe(*phase, lines),
        };
        if steps != 0 {
            ctx.act(&self.on_step, (steps,));
        }
    }

    fn same(&self, other: &Self) -> bool {
        self.on_step == other.on_step && self.style == other.style
    }
}

impl View for Stepping {
    fn build(mut self) -> Element {
        let children = self.child.take().into_iter().collect();
        Element::with_children(self, children)
    }
}

impl Styled for Stepping {
    fn style_mut(&mut self) -> &mut Style {
        &mut self.style
    }
}

impl std::fmt::Debug for Stepping {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stepping").finish_non_exhaustive()
    }
}
