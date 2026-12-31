use std::sync::{Arc, Weak};
use std::time::Duration;

use discord_core::{ChannelId, UserId, VoiceEvent, VoiceEvents, VoiceSink};
use discord_rtc::{Connection, Endpoint, Role};
use rikka_sync::Mutex;
use serde_json::json;
use tokio::runtime::Handle;
use tokio::sync::Notify;

use discord_state::Signal;
use discord_wire::{commands, snowflake};

use crate::error::{Error, Result};
use crate::session::Session;

const ANSWER_WITHIN: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(crate) struct Voice {
    inner: Mutex<Inner>,
    changed: Notify,
}

#[derive(Default)]
struct Inner {
    active: Option<Arc<Active>>,
    session: Option<VoiceSession>,
    server: Option<Server>,
}

#[derive(Clone)]
struct VoiceSession {
    guild: Option<String>,
    channel: Option<String>,
    session: String,
}

#[derive(Clone)]
struct Server {
    guild: Option<String>,
    channel: Option<String>,
    token: String,
    endpoint: Option<String>,
}

struct Active {
    guild: Option<String>,
    server: u64,
    user: UserId,
    channel: Mutex<String>,
    session: Mutex<String>,
    sink: VoiceSink,
    connection: Arc<Connection>,
    runtime: Handle,
}

impl Active {
    fn hosts(&self, guild: Option<&str>, channel: Option<&str>) -> bool {
        match (&self.guild, guild) {
            (Some(mine), Some(theirs)) => mine == theirs,
            (None, None) => channel.is_none_or(|channel| *self.channel.lock() == channel),
            _ => false,
        }
    }

    fn reopen(&self, token: String, endpoint: String) {
        let channel = snowflake::id(&self.channel.lock());
        let target = Endpoint {
            endpoint,
            token,
            server: self.server,
            channel,
            group: ChannelId::get(channel),
            user: self.user,
            session: self.session.lock().clone(),
        };
        self.runtime.spawn(self.connection.reopen(target));
    }
}

pub struct Call {
    pub channel: ChannelId,
    pub line: Line,
    pub events: VoiceEvents,
}

impl std::fmt::Debug for Call {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Call")
            .field("channel", &self.channel)
            .finish_non_exhaustive()
    }
}

pub struct Line {
    active: Arc<Active>,
    account: Weak<Session>,
}

impl std::fmt::Debug for Line {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Line")
            .field("channel", &*self.active.channel.lock())
            .finish_non_exhaustive()
    }
}

impl Line {
    pub fn send(&self, opus: &[u8]) {
        self.active.connection.send(opus);
    }

    pub fn speaking(&self, on: bool) {
        self.active.connection.speaking(on);
    }

    pub fn set_self(&self, muted: bool, deafened: bool) {
        if let Some(account) = self.account.upgrade() {
            let channel = self.active.channel.lock().clone();
            account.send(commands::voice_state(
                self.active.guild.as_deref(),
                Some(&channel),
                muted,
                deafened,
            ));
        }
    }

    pub fn leave(&self) {
        if !self.active.connection.end(None) {
            return;
        }
        if let Some(account) = self.account.upgrade() {
            account.streams().end_all(&account);
            account.voice().forget(&self.active);
            account.send(commands::voice_state(
                self.active.guild.as_deref(),
                None,
                false,
                false,
            ));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Seat {
    pub(crate) guild: Option<String>,
    pub(crate) channel: String,
    pub(crate) session: String,
}

impl Voice {
    pub(crate) fn seat(&self) -> Option<Seat> {
        let active = self.inner.lock().active.clone()?;
        if active.connection.has_ended() {
            return None;
        }
        let channel = active.channel.lock().clone();
        let session = active.session.lock().clone();
        Some(Seat {
            guild: active.guild.clone(),
            channel,
            session,
        })
    }

    pub(crate) fn signal(&self, signal: Signal) {
        let mut inner = self.inner.lock();
        match signal {
            Signal::Session {
                guild,
                channel,
                session,
            } => {
                if let Some(active) = inner.active.clone()
                    && active.hosts(guild.as_deref(), None)
                {
                    *active.session.lock() = session.clone();
                    match channel.as_deref() {
                        None => {
                            inner.active = None;
                            active.connection.end(None);
                        }
                        Some(moved) if *active.channel.lock() != moved => {
                            *active.channel.lock() = moved.to_owned();
                            active.sink.send(VoiceEvent::Moved(snowflake::id(moved)));
                        }
                        Some(_) => {}
                    }
                }
                inner.session = Some(VoiceSession {
                    guild,
                    channel,
                    session,
                });
            }
            Signal::Server {
                guild,
                channel,
                token,
                endpoint,
            } => {
                if let Some(active) = inner.active.clone()
                    && active.hosts(guild.as_deref(), channel.as_deref())
                {
                    match endpoint.clone() {
                        Some(endpoint) => active.reopen(token.clone(), endpoint),
                        None => active.connection.suspend(),
                    }
                }
                inner.server = Some(Server {
                    guild,
                    channel,
                    token,
                    endpoint,
                });
            }
        }
        drop(inner);
        self.changed.notify_waiters();
    }

    pub(crate) fn hang_up(&self, account: &Session) {
        let Some(active) = self.inner.lock().active.take() else {
            return;
        };
        account.streams().end_all(account);
        active.connection.end(None);
        account.send(commands::voice_state(
            active.guild.as_deref(),
            None,
            false,
            false,
        ));
    }

    fn forget(&self, active: &Arc<Active>) {
        let mut inner = self.inner.lock();
        if inner
            .active
            .as_ref()
            .is_some_and(|known| Arc::ptr_eq(known, active))
        {
            inner.active = None;
        }
    }

    pub(crate) async fn join(
        account: Arc<Session>,
        channel: String,
        muted: bool,
        deafened: bool,
    ) -> Result<Call> {
        let (guild, private, running, me) = {
            let state = account.state();
            (
                state.guild_of(&channel),
                state.is_private(&channel),
                state.call_running(&channel),
                state.me().to_owned(),
            )
        };
        let voice = account.voice();
        let previous = {
            let mut inner = voice.inner.lock();
            inner.session = None;
            inner.server = None;
            inner.active.take()
        };
        if let Some(previous) = previous {
            previous.connection.end(None);
            if previous.guild != guild {
                account.send(commands::voice_state(
                    previous.guild.as_deref(),
                    None,
                    false,
                    false,
                ));
            }
        }
        account.send(commands::voice_state(
            guild.as_deref(),
            Some(&channel),
            muted,
            deafened,
        ));
        let answered =
            tokio::time::timeout(ANSWER_WITHIN, voice.answered(guild.as_deref(), &channel)).await;
        let Ok((voice_session, server, endpoint)) = answered else {
            account.send(commands::voice_state(guild.as_deref(), None, false, false));
            return Err(Error::Voice(
                "Discord did not answer the voice request in time".into(),
            ));
        };
        if private && !running {
            let ringing = account
                .rest()
                .post(format!("/channels/{channel}/call/ring"))
                .json(json!({ "recipients": null }))
                .done()
                .await;
            if let Err(error) = ringing {
                account.send(commands::voice_state(guild.as_deref(), None, false, false));
                return Err(error);
            }
        }
        let host = snowflake::value(guild.as_deref().unwrap_or(&channel));
        let user = snowflake::id::<UserId>(&me);
        let (sink, events) = VoiceSink::new();
        let voice_channel: ChannelId = snowflake::id(&channel);
        let target = Endpoint {
            endpoint,
            token: server.token.clone(),
            server: host,
            channel: voice_channel,
            group: voice_channel.get(),
            user,
            session: voice_session.session.clone(),
        };
        let connection = Arc::new(Connection::new(Role::Voice, sink.clone()));
        if let Err(error) = connection.open(target).await {
            account.send(commands::voice_state(guild.as_deref(), None, false, false));
            return Err(error.into());
        }
        let active = Arc::new(Active {
            guild,
            server: host,
            user,
            channel: Mutex::new(channel.clone()),
            session: Mutex::new(voice_session.session),
            sink,
            connection,
            runtime: account.runtime().clone(),
        });
        let newest = {
            let mut inner = voice.inner.lock();
            inner.active = Some(Arc::clone(&active));
            inner.server.clone()
        };
        if let Some(newest) = newest
            && newest.token != server.token
            && active.hosts(newest.guild.as_deref(), newest.channel.as_deref())
            && let Some(endpoint) = newest.endpoint
        {
            active.reopen(newest.token, endpoint);
        }
        Ok(Call {
            channel: snowflake::id(&channel),
            line: Line {
                active,
                account: Arc::downgrade(&account),
            },
            events,
        })
    }

    async fn answered(&self, guild: Option<&str>, channel: &str) -> (VoiceSession, Server, String) {
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let inner = self.inner.lock();
                let voice_session = inner.session.clone().filter(|session| {
                    session.guild.as_deref() == guild && session.channel.as_deref() == Some(channel)
                });
                let server = inner.server.clone().filter(|server| match guild {
                    Some(guild) => server.guild.as_deref() == Some(guild),
                    None => {
                        server.guild.is_none()
                            && server
                                .channel
                                .as_deref()
                                .is_none_or(|known| known == channel)
                    }
                });
                if let (Some(voice_session), Some(server)) = (voice_session, server)
                    && let Some(endpoint) = server.endpoint.clone()
                {
                    return (voice_session, server, endpoint);
                }
            }
            notified.await;
        }
    }
}
