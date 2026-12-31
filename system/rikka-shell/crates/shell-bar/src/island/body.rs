use rikka_types::{Point, Rect};
use rikka_ui::{
    Action, Behavior, DragOffer, Element, Event, EventCtx, IntoHandler, Layout, View, Widget,
};

use crate::dock::Dock;
use crate::island::face::Face;
use crate::island::swell::{FACE, Swell, stage};

pub(crate) struct Body {
    dock: Dock,
    face: Element,
    swell: Element,
    on_hover: Action<(bool,)>,
    on_drag: Action<(bool,)>,
    on_drop: Action<(DragOffer,)>,
}

#[derive(Debug, Default)]
pub(crate) struct BodyState {
    dragged_over: bool,
}

pub(crate) fn body<Marker>(
    dock: Dock,
    face: Face,
    swell: Swell,
    on_hover: impl IntoHandler<(bool,), (), Marker>,
) -> Body {
    Body {
        dock,
        face: face.build(),
        swell: swell.build(),
        on_hover: Action::new(on_hover),
        on_drag: Action::default(),
        on_drop: Action::default(),
    }
}

impl Body {
    pub(crate) fn on_drag<Marker>(
        mut self,
        on_drag: impl IntoHandler<(bool,), (), Marker>,
    ) -> Self {
        self.on_drag = Action::new(on_drag);
        self
    }

    pub(crate) fn on_drop<Marker>(
        mut self,
        on_drop: impl IntoHandler<(DragOffer,), (), Marker>,
    ) -> Self {
        self.on_drop = Action::new(on_drop);
        self
    }
}

impl Widget for Body {
    type State = BodyState;

    fn layout(&self) -> Layout {
        stage(self.dock.edge())
    }

    fn event(&self, state: &mut BodyState, event: &Event, ctx: &mut EventCtx<'_>) {
        match event {
            Event::PointerEntered => ctx.act(&self.on_hover, (true,)),
            Event::PointerExited => ctx.act(&self.on_hover, (false,)),
            Event::DragMoved { offer, .. } => {
                let Some(accept) = shell_stash::accepts(offer) else {
                    return;
                };
                ctx.accept_drag(accept);
                ctx.set_handled();
                if !std::mem::replace(&mut state.dragged_over, true) {
                    ctx.act(&self.on_drag, (true,));
                }
            }
            Event::DragLeft => {
                if std::mem::take(&mut state.dragged_over) {
                    ctx.act(&self.on_drag, (false,));
                }
            }
            Event::DragDropped { offer, .. } => {
                state.dragged_over = false;
                ctx.set_handled();
                ctx.act(&self.on_drop, (offer.clone(),));
            }
            _ => {}
        }
    }

    fn behavior(&self, _state: &BodyState) -> Behavior {
        Behavior::TRACKS_HOVER
    }

    fn hit_test(&self, _bounds: Rect, _point: Point) -> bool {
        false
    }

    fn debug_name(&self) -> &'static str {
        "IslandBody"
    }
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Body").finish_non_exhaustive()
    }
}

impl View for Body {
    fn build(mut self) -> Element {
        let face = std::mem::replace(&mut self.face, Element::empty()).keyed(FACE);
        let swell = std::mem::replace(&mut self.swell, Element::empty());
        Element::with_children(self, vec![face, swell])
    }
}
