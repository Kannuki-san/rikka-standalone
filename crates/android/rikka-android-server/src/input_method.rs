use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, CharSequence, Parcelable as _, Reader, Result, Writer};
use rikka_android_interfaces::com::android::internal::inputmethod::{
    IInputMethodClientProxy, IInputMethodSession, IInputMethodSessionServer,
    IRemoteInputConnectionProxy,
};
use rikka_android_interfaces::com::android::internal::view::IInputMethodManager;
use rikka_android_types::{CursorAnchorInfo, EditorInfo, InputBindResult};
use rikka_types::{Rect, TextTarget};

use crate::System;

const NAME: &str = "sh.rikka.android/.InputMethod";
const PRESENT: i32 = 1;
const AFTER_TEXT: i32 = 1;
const DISPLAY: i32 = 0;
/// Now, whenever it moves, and only where the cursor is.
const CURSOR_UPDATES: i32 = 1 | 1 << 1;
const INSERTION_MARKER: i32 = 1 << 4;

const KIND: i32 = 0xf;
const VARIANT: i32 = 0xfff;
const PASSWORDS: [i32; 4] = [0x81, 0x91, 0xe1, 0x12];

/// The view that takes text, and how the desktop's input method reaches it.
#[derive(Debug, Default)]
pub(crate) struct Writing {
    view: Option<View>,
    /// Counts the views that have taken text.
    session: u32,
}

#[derive(Debug)]
struct View {
    process: i32,
    task: i32,
    connection: IRemoteInputConnectionProxy,
    is_secret: bool,
    caret: Rect,
    is_composing: bool,
}

/// The connection an app gave last is the one that is meant.
fn header(parcel: &mut Writer) {
    const SESSION: i32 = 0;
    parcel.i32(PRESENT);
    parcel.i32(SESSION);
}

fn styled(parcel: &mut Writer, text: &str) {
    parcel.optional(Some(CharSequence(Some(text.to_owned()))), |parcel, text| {
        text.write(parcel)
    });
}

impl View {
    fn compose(&mut self, text: &str) -> Result<()> {
        if text.is_empty() && !self.is_composing {
            return Ok(());
        }
        self.is_composing = !text.is_empty();
        self.connection.set_composing_text(|parcel| {
            header(parcel);
            styled(parcel, text);
            parcel.i32(AFTER_TEXT);
        })?;
        if text.is_empty() {
            self.connection.finish_composing_text(header)?;
        }
        Ok(())
    }

    fn write(&mut self, text: &str) -> Result<()> {
        self.is_composing = false;
        self.connection.commit_text(|parcel| {
            header(parcel);
            styled(parcel, text);
            parcel.i32(AFTER_TEXT);
        })?;
        Ok(())
    }

    /// Asks to be told where the cursor is.
    fn follow_cursor(&self) -> Result<()> {
        self.connection
            .request_cursor_updates_with_filter(|parcel| {
                header(parcel);
                parcel.i32(CURSOR_UPDATES);
                parcel.i32(INSERTION_MARKER);
                parcel.i32(DISPLAY);
                parcel.i32(PRESENT);
                parcel.bool(false);
                parcel.binder(None);
            })?;
        Ok(())
    }
}

impl System {
    pub(crate) fn compose_text(&self, task: i32, text: &str) {
        self.with_view(task, |view| view.compose(text));
    }

    pub(crate) fn write_text(&self, task: i32, text: &str) {
        self.with_view(task, |view| view.write(text));
    }

    fn with_view(&self, task: i32, act: impl FnOnce(&mut View) -> Result<()>) {
        let mut writing = self.writing.lock();
        let Some(view) = writing.view.as_mut().filter(|view| view.task == task) else {
            tracing::debug!(task, "no view takes text");
            return;
        };
        if let Err(error) = act(view) {
            tracing::debug!(%error, "view takes no text");
        }
    }

    /// Lets the desktop's input method know where text goes.
    fn show_writing(&self, writing: &Writing) {
        if let Some(view) = &writing.view {
            let target = TextTarget {
                caret: view.caret,
                sensitive: view.is_secret,
                session: writing.session,
            };
            self.desktop.write(view.task, Some(target));
        }
    }

    fn stop_writing(&self, process: i32) {
        let mut writing = self.writing.lock();
        tracing::debug!(process, "stops input");
        if let Some(view) = writing.view.take_if(|view| view.process == process) {
            self.desktop.write(view.task, None);
        }
    }

    pub(crate) fn forget_writing(&self, process: i32) {
        self.stop_writing(process);
    }
}

pub(crate) struct InputMethodManager(pub(crate) Arc<System>);

impl IInputMethodManager for InputMethodManager {
    fn add_client(
        &self,
        _: Caller,
        client: Option<Binder>,
        _: Option<Binder>,
        _: i32,
    ) -> Result<()> {
        match client {
            Some(client) => IInputMethodClientProxy(client).set_active(&true, &false),
            None => Ok(()),
        }
    }

    fn start_input_or_window_gained_focus(
        &self,
        caller: Caller,
        data: &mut Reader,
        _: &mut Writer,
    ) -> Result<()> {
        let _reason = data.i32()?;
        let client = data.binder()?.map(IInputMethodClientProxy);
        let window = data.binder()?;
        let (_flags, _soft_input_mode, _window_flags) = (data.i32()?, data.i32()?, data.i32()?);
        let editor = data.optional(EditorInfo::read)?;
        let connection = data.binder()?;
        let _accessibility = data.binder()?;
        let _control = data.binder()?;
        let (_target_version, _user) = (data.i32()?, data.i32()?);
        let _back = data.optional(Reader::binder)?;
        let _is_shown = data.bool()?;
        let sequence = data.i32()?;

        self.0.stop_writing(caller.process);
        let task = {
            let state = self.0.state.lock();
            let found = state
                .windows
                .iter()
                .find(|known| Some(&known.client.0) == window.as_ref());
            found.map(|window| window.task)
        };
        let editor = editor.filter(|editor| editor.input_type & KIND != 0);
        tracing::debug!(
            ?task,
            ?editor,
            has_connection = connection.is_some(),
            "starts input"
        );
        let mut session = None;
        if let (Some(editor), Some(connection), Some(task)) = (editor, connection, task) {
            let view = View {
                process: caller.process,
                task,
                connection: IRemoteInputConnectionProxy(connection),
                is_secret: PASSWORDS.contains(&(editor.input_type & VARIANT)),
                caret: Rect::default(),
                is_composing: false,
            };
            view.follow_cursor()?;
            let mut writing = self.0.writing.lock();
            writing.session += 1;
            writing.view = Some(view);
            self.0.show_writing(&writing);
            let number = writing.session;
            let system = Arc::clone(&self.0);
            session = Some(Binder::new(IInputMethodSessionServer(Session {
                system,
                number,
            })));
        }
        let result = InputBindResult {
            session,
            method: Some(NAME.to_owned()),
            sequence: 1,
            ..InputBindResult::default()
        };
        if let Some(client) = client {
            client.on_start_input_result(|parcel| {
                parcel.optional(Some(&result), |parcel, result| result.write(parcel));
                parcel.i32(sequence);
            })?;
        }
        Ok(())
    }
}

/// What the view that takes text tells of itself.
struct Session {
    system: Arc<System>,
    number: u32,
}

/// The place of the cursor on the screen.
fn caret(info: &CursorAnchorInfo) -> Option<Rect> {
    let matrix: &[f32; 9] = info.matrix.as_deref()?.try_into().ok()?;
    let place = |x: f32, y: f32| {
        (
            matrix[0] * x + matrix[1] * y + matrix[2],
            matrix[3] * x + matrix[4] * y + matrix[5],
        )
    };
    let (left, top) = place(info.marker_x, info.marker_top);
    let (_, bottom) = place(info.marker_x, info.marker_bottom);
    let is_known = [left, top, bottom].iter().all(|side| side.is_finite());
    is_known.then(|| Rect::new(left, top, 1.0, (bottom - top).max(1.0)))
}

impl IInputMethodSession for Session {
    fn update_cursor_anchor_info(
        &self,
        _: Caller,
        data: &mut Reader,
        _: &mut Writer,
    ) -> Result<()> {
        let Some(info) = data.optional(CursorAnchorInfo::read)? else {
            return Ok(());
        };
        let mut writing = self.system.writing.lock();
        if writing.session != self.number {
            return Ok(());
        }
        if let (Some(view), Some(caret)) = (&mut writing.view, caret(&info)) {
            view.caret = caret;
        }
        self.system.show_writing(&writing);
        Ok(())
    }

    fn finish_input(&self, caller: Caller) -> Result<()> {
        if self.system.writing.lock().session == self.number {
            self.system.stop_writing(caller.process);
        }
        Ok(())
    }
}
