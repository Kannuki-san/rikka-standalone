use glam::Vec2;
use rikka_types::Point;
use rikka_ui::{
    Action, Behavior, DRAG_SLOP, Event, EventCtx, Modifiers, PaintCtx, PointerButton, Widget,
};

use crate::model::scene::SharedScene;

pub(crate) struct Grip {
    pub(crate) scene: SharedScene,
    pub(crate) on_travel: Action<()>,
    pub(crate) on_point: Action<(Vec2, Vec2)>,
}

impl std::fmt::Debug for Grip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grip").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug)]
enum Hold {
    Press(Point),
    Turn,
    Pan,
}

#[derive(Debug, Default)]
pub(crate) struct Held {
    hold: Option<(Point, Hold)>,
}

impl Widget for Grip {
    type State = Held;

    fn paint(&self, _: &mut Held, _: &mut PaintCtx<'_>) {}

    fn event(&self, state: &mut Held, event: &Event, ctx: &mut EventCtx<'_>) {
        match *event {
            Event::PointerPressed {
                position,
                button,
                modifiers,
            } => {
                let hold = match button {
                    PointerButton::Primary if modifiers.shift => Hold::Pan,
                    PointerButton::Primary => Hold::Press(position),
                    PointerButton::Middle => Hold::Pan,
                    _ => return,
                };
                state.hold = Some((position, hold));
                ctx.capture_pointer();
            }
            Event::PointerMoved(position) => {
                let Some((before, mut hold)) = state.hold else {
                    return;
                };
                if let Hold::Press(from) = hold {
                    if from.distance(position) <= DRAG_SLOP {
                        return;
                    }
                    hold = Hold::Turn;
                }
                state.hold = Some((position, hold));
                let (x, y) = (position.x - before.x, position.y - before.y);
                {
                    let mut scene = self.scene.lock();
                    match hold {
                        Hold::Pan => scene.pan(x, y, ctx.bounds().height()),
                        Hold::Turn | Hold::Press(_) => scene.turn(x, y),
                    }
                }
                ctx.act(&self.on_travel, ());
                ctx.request_paint();
            }
            Event::PointerReleased { .. } => {
                if let Some((_, Hold::Press(at))) = state.hold.take() {
                    let bounds = ctx.bounds();
                    let at = Vec2::new(at.x - bounds.x(), at.y - bounds.y());
                    let size = Vec2::new(bounds.width(), bounds.height());
                    ctx.act(&self.on_point, (at, size));
                }
                ctx.release_pointer();
            }
            Event::PointerCancelled => state.hold = None,
            Event::Scroll {
                delta, modifiers, ..
            } if modifiers == Modifiers::NONE => {
                self.scene.lock().dolly(delta.zoom());
                ctx.act(&self.on_travel, ());
                ctx.request_paint();
            }
            _ => {}
        }
    }

    fn behavior(&self, _: &Held) -> Behavior {
        Behavior::FOCUSABLE
    }
}
