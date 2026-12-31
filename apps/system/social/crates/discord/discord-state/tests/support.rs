use std::time::Instant;

use discord_core::{ChannelId, Unread, Update};
use discord_state::{Moment, Outcome, State};
use serde_json::{Value, json};

pub(crate) const START: i64 = 1_700_000_000_000;
pub(crate) const TEXT: &str = "20";
pub(crate) const THREAD: &str = "21";
pub(crate) const FORUM: &str = "22";
pub(crate) const DIRECT: &str = "30";
pub(crate) const ME: &str = "100";

pub(crate) fn at(unix_ms: i64) -> Moment {
    Moment {
        unix_ms,
        instant: Instant::now(),
    }
}

pub(crate) fn ready(last_message: &str, reads: &Value) -> Value {
    json!({
        "user": {"id": ME, "username": "me"},
        "session_id": "session",
        "guilds": [{
            "id": "10",
            "name": "Home",
            "owner_id": "1",
            "joined_at": "2015-01-01T00:00:00+00:00",
            "roles": [{"id": "10", "permissions": "66560"}],
            "channels": [
                {"id": TEXT, "type": 0, "guild_id": "10", "name": "general",
                 "last_message_id": last_message},
                {"id": FORUM, "type": 15, "guild_id": "10", "name": "help",
                 "last_message_id": last_message}
            ],
            "threads": [
                {"id": THREAD, "type": 11, "guild_id": "10", "parent_id": TEXT, "name": "thread",
                 "last_message_id": last_message, "member": {}}
            ],
            "members": [{"user": {"id": ME, "username": "me"}, "roles": []}]
        }],
        "private_channels": [
            {"id": DIRECT, "type": 1, "recipient_ids": ["7"], "last_message_id": last_message}
        ],
        "read_state": {"entries": reads, "partial": false}
    })
}

pub(crate) fn started(ready: &Value) -> (State, Outcome) {
    let mut state = State::new(at(START));
    let held = state.dispatch("READY", &ready.to_string(), at(START));
    assert!(held.updates.is_empty());
    let outcome = state.dispatch("READY_SUPPLEMENTAL", "{}", at(START));
    (state, outcome)
}

pub(crate) fn signed_in(last_message: &str, reads: &Value) -> State {
    started(&ready(last_message, reads)).0
}

pub(crate) fn send(state: &mut State, event: &str, data: &Value) -> Outcome {
    state.dispatch(event, &data.to_string(), at(START))
}

pub(crate) fn unreads(outcome: &Outcome) -> Vec<Unread> {
    outcome
        .updates
        .iter()
        .filter_map(|update| match update {
            Update::Unread(unread) => Some(unread.clone()),
            _ => None,
        })
        .collect()
}

pub(crate) fn unread_in(outcome: &Outcome, channel: &str) -> Unread {
    let channel: ChannelId = channel.parse().unwrap();
    unreads(outcome)
        .into_iter()
        .rfind(|unread| unread.channel == channel)
        .unwrap()
}
