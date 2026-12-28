use rikka_wayland::{Display, EventLoop};
use rikka_wayland_client::Route;
use rikka_wayland_client::wl_seat::WlSeat;
use rikka_wayland_client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use rikka_wayland_client::zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3};

use super::worker::State;
use crate::geometry::Rect;
use crate::writing::{self, Composition, Field};

#[derive(Debug)]
pub(super) struct Writing {
    input: Option<ZwpTextInputV3>,
    window: u32,
    wanted: Option<Field>,
    told: Option<Field>,
    caret: Option<(u32, Rect)>,
    pending: Composition,
    is_open: bool,
}

impl Writing {
    pub(super) fn new(display: &Display, route: &Route, seat: Option<&WlSeat>) -> Self {
        let manager: Option<ZwpTextInputManagerV3> = display.bind_optional_on(route, 1..=1);
        Self {
            input: manager
                .zip(seat)
                .map(|(manager, seat)| manager.get_text_input(seat)),
            window: 0,
            wanted: None,
            told: None,
            caret: None,
            pending: Composition::default(),
            is_open: false,
        }
    }

    pub(super) fn listen(events: &mut EventLoop<State>) {
        events.on::<ZwpTextInputV3>(|state, _, event| state.writing.told(event));
    }

    fn told(&mut self, event: zwp_text_input_v3::Event) {
        tracing::trace!(?event, window = self.window, "input method");
        match event {
            zwp_text_input_v3::Event::Enter { surface } => {
                self.window = surface.key::<u32>().unwrap_or_default();
                self.told = None;
                self.tell();
            }
            zwp_text_input_v3::Event::Leave { surface }
                if surface.key::<u32>() == Some(self.window) =>
            {
                if self.is_open {
                    self.is_open = false;
                    writing::compose(self.window, Composition::default());
                }
                if self.told.take().is_some()
                    && let Some(input) = &self.input
                {
                    input.disable();
                    input.commit();
                }
                self.window = 0;
                self.pending = Composition::default();
            }
            zwp_text_input_v3::Event::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                let text = text.unwrap_or_default();
                let place = |at: i32| {
                    let at = usize::try_from(at).ok()?;
                    text.is_char_boundary(at).then_some(at)
                };
                self.pending.chosen = place(cursor_begin).zip(place(cursor_end));
                self.pending.open = text;
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                self.pending.committed = text.unwrap_or_default();
            }
            zwp_text_input_v3::Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => self.pending.removed = (before_length, after_length),
            zwp_text_input_v3::Event::Done { .. } => {
                let done = std::mem::take(&mut self.pending);
                let is_nothing = done == Composition::default() && !self.is_open;
                if self.window != 0 && !is_nothing {
                    self.is_open = !done.open.is_empty();
                    writing::compose(self.window, done);
                }
            }
            _ => {}
        }
    }

    pub(super) fn attend(&mut self, field: Option<Field>) {
        tracing::debug!(?field, window = self.window, "attend");
        self.wanted = field;
        self.tell();
    }

    pub(super) fn show_caret(&mut self, window: u32, area: Rect) {
        if self.caret.replace((window, area)) != Some((window, area))
            && self.told.is_some()
            && let Some(input) = &self.input
        {
            self.place(input);
            input.commit();
        }
    }

    fn place(&self, input: &ZwpTextInputV3) {
        if let Some((window, area)) = self.caret
            && window == self.window
        {
            let (width, height) = (area.width().max(1), area.height().max(1));
            input.set_cursor_rectangle(area.left, area.top, width, height);
        }
    }

    fn tell(&mut self) {
        let Some(input) = &self.input else {
            return;
        };
        if self.window == 0 || self.wanted == self.told {
            return;
        }
        tracing::debug!(wanted = ?self.wanted, "program takes text");
        match self.wanted {
            Some(field) => {
                let (hint, purpose) = if field.is_secret {
                    (ContentHint::SENSITIVE_DATA, ContentPurpose::Password)
                } else {
                    (ContentHint::empty(), ContentPurpose::Normal)
                };
                input.enable();
                input.set_content_type(hint, purpose);
                self.place(input);
            }
            None => input.disable(),
        }
        input.commit();
        self.told = self.wanted;
    }
}
