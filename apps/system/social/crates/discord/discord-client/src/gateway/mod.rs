mod farewell;

use std::sync::{Arc, Weak};
use std::time::Duration;

use discord_core::LinkState;
use discord_rate_limit::Pace;
use discord_wire::{Closing, Frame, Hello, Inflater, ReadySession, commands};
use futures_channel::oneshot;
use rand::RngExt;
use rikka_net::{CloseCode, CloseFrame, Message, header};
use serde_json::Value;
use serde_json::value::RawValue;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::identity::{Identity, ORIGIN, USER_AGENT};
use crate::rest::Token;

const GATEWAY: &str = "wss://gateway.discord.gg";
const QUERY: &str = "/?encoding=json&v=9&compress=zlib-stream";
const LONGEST_BACKOFF: Duration = Duration::from_secs(60);
const FAREWELL_PATIENCE: Duration = Duration::from_secs(1);
const MOST_COMMANDS: usize = 110;
const COMMANDS_WITHIN: Duration = Duration::from_secs(60);
const SILENT_CONNECTION: CloseCode = CloseCode::new(4000);

use farewell::Visit;
pub use farewell::wait_for_closed_sessions;

pub(crate) trait Listener: Send + Sync + 'static {
    fn dispatch(&self, event: &str, data: &str);

    fn link(&self, state: LinkState);

    fn renewed(&self, token: &str);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum First {
    Ready,
    SignedOut,
    Offline,
}

#[derive(Clone, Debug)]
pub(crate) struct Gateway {
    commands: mpsc::UnboundedSender<Value>,
    stop: Arc<watch::Sender<bool>>,
}

impl Gateway {
    pub(crate) fn start(
        runtime: &Handle,
        token: Arc<Token>,
        identity: Arc<Identity>,
        listener: Weak<dyn Listener>,
    ) -> (Gateway, oneshot::Receiver<First>) {
        let (commands, inbox) = mpsc::unbounded_channel();
        let (stop, stopped) = watch::channel(false);
        let (first, outcome) = oneshot::channel();
        let connection = Connection {
            client: rikka_net::Client::new(),
            token,
            identity,
            listener,
            inbox,
            stopped,
            first: Some(first),
            session: None,
            sequence: None,
            healthy: false,
        };
        let visit = Visit::begin();
        runtime.spawn(async move {
            let _visit = visit;
            connection.run().await;
        });
        let gateway = Gateway {
            commands,
            stop: Arc::new(stop),
        };
        (gateway, outcome)
    }

    pub(crate) fn send(&self, payload: Value) {
        let _ = self.commands.send(payload);
    }

    pub(crate) fn close(&self) {
        let _ = self.stop.send(true);
    }
}

struct Session {
    id: String,
    resume_url: Option<String>,
}

enum Ended {
    Resume,
    Restart,
    SignedOut,
    Stopped,
}

impl From<Closing> for Ended {
    fn from(closing: Closing) -> Ended {
        match closing {
            Closing::Resume => Ended::Resume,
            Closing::Restart => Ended::Restart,
            Closing::SignedOut => Ended::SignedOut,
        }
    }
}

struct Connection {
    client: rikka_net::Client,
    token: Arc<Token>,
    identity: Arc<Identity>,
    listener: Weak<dyn Listener>,
    inbox: mpsc::UnboundedReceiver<Value>,
    stopped: watch::Receiver<bool>,
    first: Option<oneshot::Sender<First>>,
    session: Option<Session>,
    sequence: Option<u64>,
    healthy: bool,
}

struct Beat {
    every: Duration,
    next: Instant,
    acknowledged: bool,
}

impl Connection {
    async fn run(mut self) {
        let mut attempt = 0u32;
        loop {
            if attempt == 0 {
                self.announce(LinkState::Connecting);
            }
            match self.connect_and_serve().await {
                Ended::Stopped => return,
                Ended::SignedOut => {
                    self.resolve_first(First::SignedOut);
                    self.announce(LinkState::SignedOut);
                    return;
                }
                Ended::Restart => {
                    self.session = None;
                    self.sequence = None;
                }
                Ended::Resume => {}
            }
            if self.listener.strong_count() == 0 {
                return;
            }
            if std::mem::take(&mut self.healthy) {
                attempt = 0;
            }
            attempt += 1;
            self.announce(LinkState::Reconnecting { attempt });
            tokio::select! {
                () = tokio::time::sleep(backoff(attempt)) => {}
                () = told_to_stop(&mut self.stopped) => return,
            }
        }
    }

    async fn connect_and_serve(&mut self) -> Ended {
        let mut stopped = self.stopped.clone();
        let opened = tokio::select! {
            opened = self.open() => opened,
            () = told_to_stop(&mut stopped) => return Ended::Stopped,
        };
        match opened {
            Ok(socket) => self.serve(socket).await,
            Err(error) => {
                tracing::debug!(%error, "Discord gateway unreachable");
                self.resolve_first(First::Offline);
                if let Some(session) = self.session.as_mut() {
                    session.resume_url = None;
                }
                Ended::Resume
            }
        }
    }

    async fn open(&self) -> Result<rikka_net::WebSocket, rikka_net::Error> {
        let base = self
            .session
            .as_ref()
            .and_then(|session| session.resume_url.as_deref())
            .unwrap_or(GATEWAY)
            .trim_end_matches('/');
        self.client
            .websocket(format!("{base}{QUERY}"))
            .header(header::USER_AGENT, USER_AGENT)
            .header(header::ORIGIN, ORIGIN)
            .no_heartbeat()
            .connect()
            .await
    }

    async fn serve(&mut self, mut socket: rikka_net::WebSocket) -> Ended {
        let mut inflater = Inflater::new();
        let mut beat: Option<Beat> = None;
        let mut identified = false;
        let mut pace = Pace::new(MOST_COMMANDS, COMMANDS_WITHIN);
        loop {
            let held = pace.held_until(std::time::Instant::now());
            let wake = beat.as_ref().map_or_else(far_future, |beat| beat.next);
            tokio::select! {
                received = socket.recv() => {
                    let text = match received {
                        Some(Ok(Message::Binary(bytes))) => match inflater.push(&bytes) {
                            Ok(Some(text)) => text,
                            Ok(None) => continue,
                            Err(error) => {
                                tracing::warn!(%error, "dropping Discord gateway connection");
                                return Ended::Resume;
                            }
                        },
                        Some(Ok(Message::Text(text))) => text.into_bytes(),
                        Some(Ok(Message::Close(frame))) => {
                            return Closing::from_code(frame.map(|frame| frame.code.get())).into();
                        }
                        Some(Ok(_)) => continue,
                        Some(Err(error)) => {
                            tracing::debug!(%error, "Discord gateway connection dropped");
                            return Ended::Resume;
                        }
                        None => return Ended::Resume,
                    };
                    let Ok(frame) = serde_json::from_slice::<Frame<'_>>(&text) else {
                        tracing::debug!("skipping unreadable gateway payload");
                        continue;
                    };
                    if let Some(sequence) = frame.s {
                        self.sequence = Some(sequence);
                    }
                    match frame.op {
                        0 => {
                            let event = frame.t.unwrap_or_default();
                            let data = frame.d.map_or("null", RawValue::get);
                            if event == "READY" {
                                if let Ok(ready) = serde_json::from_str::<ReadySession>(data) {
                                    if let Some(token) = ready.auth_token.as_deref().filter(|token| !token.is_empty()) {
                                        self.renew(token);
                                    }
                                    self.session = Some(Session {
                                        resume_url: ready.resume_url().map(str::to_owned),
                                        id: ready.session_id,
                                    });
                                }
                                identified = true;
                                self.healthy = true;
                                self.resolve_first(First::Ready);
                                self.announce(LinkState::Online);
                            } else if event == "RESUMED" {
                                identified = true;
                                self.healthy = true;
                                self.resolve_first(First::Ready);
                                self.announce(LinkState::Online);
                            }
                            let Some(listener) = self.listener.upgrade() else {
                                return Ended::Stopped;
                            };
                            listener.dispatch(event, data);
                        }
                        1 => {
                            if send(&mut socket, &commands::heartbeat(self.sequence)).await.is_err() {
                                return Ended::Resume;
                            }
                        }
                        7 => return Ended::Resume,
                        9 => {
                            let resumable = frame.d.is_some_and(|data| data.get() == "true");
                            return if resumable { Ended::Resume } else { Ended::Restart };
                        }
                        10 => {
                            let every = frame
                                .d
                                .and_then(|data| serde_json::from_str::<Hello>(data.get()).ok())
                                .map_or(Duration::from_secs(41), |hello| Duration::from_millis(hello.heartbeat_interval));
                            let jitter: f64 = rand::rng().random_range(0.0..1.0);
                            beat = Some(Beat {
                                every,
                                next: Instant::now() + every.mul_f64(jitter),
                                acknowledged: true,
                            });
                            let greeting = match &self.session {
                                Some(session) => commands::resume(&self.token.reveal(), &session.id, self.sequence),
                                None => commands::identify(&self.token.reveal(), &self.identity.properties(true)),
                            };
                            if send(&mut socket, &greeting).await.is_err() {
                                return Ended::Resume;
                            }
                        }
                        11 => {
                            if let Some(beat) = beat.as_mut() {
                                beat.acknowledged = true;
                            }
                        }
                        _ => {}
                    }
                }
                () = tokio::time::sleep_until(held.map_or_else(far_future, Instant::from_std)), if held.is_some() => {}
                command = self.inbox.recv(), if identified && held.is_none() => {
                    let Some(payload) = command else {
                        return self.part(socket, identified).await;
                    };
                    pace.sent(std::time::Instant::now());
                    if send(&mut socket, &payload).await.is_err() {
                        return Ended::Resume;
                    }
                }
                () = told_to_stop(&mut self.stopped) => return self.part(socket, identified).await,
                () = tokio::time::sleep_until(wake), if beat.is_some() => {
                    let Some(state) = beat.as_mut() else {
                        continue;
                    };
                    if !state.acknowledged {
                        tracing::debug!("Discord gateway missed heartbeat ack");
                        let _ = socket
                            .close_with(CloseFrame::new(SILENT_CONNECTION, ""))
                            .await;
                        return Ended::Resume;
                    }
                    state.acknowledged = false;
                    state.next = Instant::now() + state.every;
                    if send(&mut socket, &commands::heartbeat(self.sequence)).await.is_err() {
                        return Ended::Resume;
                    }
                }
            }
        }
    }

    async fn part(&mut self, mut socket: rikka_net::WebSocket, identified: bool) -> Ended {
        let goodbye = async {
            while identified && let Ok(payload) = self.inbox.try_recv() {
                send(&mut socket, &payload).await?;
            }
            socket.close().await
        };
        match tokio::time::timeout(FAREWELL_PATIENCE, goodbye).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::debug!(%error, "Discord gateway did not close cleanly"),
            Err(_) => tracing::debug!("Discord gateway did not close in time"),
        }
        Ended::Stopped
    }

    fn renew(&self, token: &str) {
        self.token.renew(token.to_owned());
        if let Some(listener) = self.listener.upgrade() {
            listener.renewed(token);
        }
    }

    fn announce(&self, state: LinkState) {
        if let Some(listener) = self.listener.upgrade() {
            listener.link(state);
        }
    }

    fn resolve_first(&mut self, outcome: First) {
        if let Some(first) = self.first.take() {
            let _ = first.send(outcome);
        }
    }
}

async fn send(socket: &mut rikka_net::WebSocket, payload: &Value) -> Result<(), rikka_net::Error> {
    socket.send_text(payload.to_string()).await
}

async fn told_to_stop(stopped: &mut watch::Receiver<bool>) {
    let _ = stopped.wait_for(|stop| *stop).await;
}

fn backoff(attempt: u32) -> Duration {
    let base = Duration::from_secs(1u64 << attempt.min(6)).min(LONGEST_BACKOFF);
    let jitter = Duration::from_millis(rand::rng().random_range(0..4000));
    base + jitter
}

fn far_future() -> Instant {
    Instant::now() + Duration::from_secs(24 * 60 * 60)
}
