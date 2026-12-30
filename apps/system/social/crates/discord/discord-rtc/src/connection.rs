use std::sync::Arc;

use discord_core::{EncodedVideo, Error, Result, VideoShape, VoiceEvent, VoiceSink};
use futures_util::future::{AbortHandle, AbortRegistration, Abortable, Aborted};
use rikka_sync::{Mutex, MutexGuard};

use crate::endpoint::{Endpoint, Role};
use crate::transport::Transport;

/// The voice connection of one call or stream, which moves to another server while it goes on.
///
/// Only the newest [`Connection::open`] or [`Connection::reopen`] counts: it takes over what is
/// spoken and shown, and the ones before it are given up. [`VoiceEvent::Ended`] follows when the
/// server ends the call, when moving fails and when [`Connection::end`] is called, never when a
/// server is left for the next one.
pub struct Connection {
    role: Role,
    sink: VoiceSink,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    has_ended: bool,
    opening: Option<AbortHandle>,
    transport: Option<Transport>,
    is_speaking: bool,
    shape: Option<VideoShape>,
}

struct Attempt {
    handle: AbortHandle,
    registration: AbortRegistration,
}

impl Connection {
    #[must_use]
    pub fn new(role: Role, sink: VoiceSink) -> Connection {
        Connection {
            role,
            sink,
            state: Mutex::default(),
        }
    }

    /// Connects to `endpoint` in place of the server used so far.
    pub async fn open(&self, endpoint: Endpoint) -> Result<()> {
        let attempt = self.begin();
        self.complete(endpoint, attempt).await
    }

    /// Moves to `endpoint` and ends the call when that fails.
    ///
    /// The server used so far is left at once, before the returned future runs.
    pub fn reopen(
        self: &Arc<Self>,
        endpoint: Endpoint,
    ) -> impl Future<Output = ()> + Send + 'static {
        let connection = Arc::clone(self);
        let attempt = self.begin();
        async move {
            let handle = attempt.handle.clone();
            if let Err(error) = connection.complete(endpoint, attempt).await {
                let state = connection.state.lock();
                if !handle.is_aborted() {
                    connection.finish(state, Some(error));
                }
            }
        }
    }

    /// Leaves the server and waits for the next [`Connection::reopen`].
    pub fn suspend(&self) {
        self.state.lock().leave();
    }

    /// Ends the call for good and returns whether it was still going on.
    pub fn end(&self, error: Option<Error>) -> bool {
        self.finish(self.state.lock(), error)
    }

    #[must_use]
    pub fn has_ended(&self) -> bool {
        self.state.lock().has_ended
    }

    pub fn send(&self, opus: &[u8]) {
        if let Some(transport) = &self.state.lock().transport {
            transport.send(opus);
        }
    }

    pub fn speaking(&self, on: bool) {
        let mut state = self.state.lock();
        state.is_speaking = on;
        if let Some(transport) = &state.transport {
            transport.speaking(on);
        }
    }

    pub fn send_video(&self, frame: EncodedVideo) {
        if let Some(transport) = &self.state.lock().transport {
            transport.send_video(frame);
        }
    }

    pub fn show_video(&self, shape: Option<VideoShape>) {
        let mut state = self.state.lock();
        state.shape = shape;
        if let Some(transport) = &state.transport {
            transport.show_video(shape);
        }
    }

    pub fn refresh(&self, source: u32) {
        if let Some(transport) = &self.state.lock().transport {
            transport.refresh(source);
        }
    }

    fn begin(&self) -> Attempt {
        let (handle, registration) = AbortHandle::new_pair();
        let mut state = self.state.lock();
        state.leave();
        match state.has_ended {
            true => handle.abort(),
            false => state.opening = Some(handle.clone()),
        }
        Attempt {
            handle,
            registration,
        }
    }

    async fn complete(&self, endpoint: Endpoint, attempt: Attempt) -> Result<()> {
        let opening = Transport::open(endpoint, self.role, self.sink.clone());
        let opened = match Abortable::new(opening, attempt.registration).await {
            Ok(opened) => opened?,
            Err(Aborted) => return Err(given_up()),
        };
        let mut state = self.state.lock();
        if attempt.handle.is_aborted() {
            return Err(given_up());
        }
        state.opening = None;
        if state.is_speaking {
            opened.speaking(true);
        }
        if state.shape.is_some() {
            opened.show_video(state.shape);
            self.sink.send(VoiceEvent::KeyframeWanted);
        }
        state.transport = Some(opened);
        Ok(())
    }

    fn finish(&self, mut state: MutexGuard<'_, State>, error: Option<Error>) -> bool {
        state.leave();
        let was_going_on = !std::mem::replace(&mut state.has_ended, true);
        drop(state);
        if was_going_on {
            self.sink.send(VoiceEvent::Ended(error));
        }
        was_going_on
    }
}

impl State {
    fn leave(&mut self) {
        if let Some(opening) = self.opening.take() {
            opening.abort();
        }
        self.transport = None;
    }
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.state.lock();
        formatter
            .debug_struct("Connection")
            .field("role", &self.role)
            .field("has_ended", &state.has_ended)
            .field("transport", &state.transport)
            .finish_non_exhaustive()
    }
}

fn given_up() -> Error {
    Error::voice("the voice connection was given up")
}
