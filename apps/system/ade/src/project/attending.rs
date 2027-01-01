use ade_turns::{Touch, Turns};
use rikka_app::prelude::*;

pub(super) fn attend(turns: &Turns, event: &Event) {
    match touch(event) {
        Some(touch) => turns.person(touch),
        None => turns.mark_used(),
    }
}

fn touch(event: &Event) -> Option<Touch> {
    match event {
        Event::PointerPressed { button, .. } => Some(Touch::Pressed(*button)),
        Event::PointerReleased { button, .. } => Some(Touch::Released(*button)),
        Event::PointerCancelled => Some(Touch::LetGo),
        Event::Scroll { .. } | Event::KeyPressed { .. } | Event::Commit(_) => Some(Touch::Used),
        _ => None,
    }
}
