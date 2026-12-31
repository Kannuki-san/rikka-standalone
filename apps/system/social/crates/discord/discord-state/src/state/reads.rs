use std::collections::HashMap;

use discord_core::{ChannelId, MessageId, Unread};

use discord_wire::ReadState;
use discord_wire::snowflake;

pub(crate) const CHANNEL: u8 = 0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ack {
    pub channel: String,
    pub message: String,
    pub flags: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Entry {
    last_read: Option<String>,
    mentions: u32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Reads {
    entries: HashMap<String, Entry>,
}

pub(crate) struct ChannelActivity<'a> {
    pub(crate) channel: &'a str,
    pub(crate) last_message: Option<&'a str>,
    pub(crate) tracked_since: Option<i64>,
    pub(crate) quiet: bool,
}

pub(crate) struct Acknowledged<'a> {
    pub(crate) channel: &'a str,
    pub(crate) message: Option<&'a str>,
    pub(crate) mentions: Option<u32>,
    pub(crate) manual: bool,
    pub(crate) last_message: Option<&'a str>,
}

impl Reads {
    pub(crate) fn load(states: &[ReadState]) -> Reads {
        let entries = states
            .iter()
            .filter(|state| state.read_state_type == CHANNEL)
            .map(|state| {
                let entry = Entry {
                    last_read: state.last_message_id.clone(),
                    mentions: state.mention_count,
                };
                (state.id.clone(), entry)
            })
            .collect();
        Reads { entries }
    }

    pub(crate) fn unread(&self, activity: &ChannelActivity<'_>) -> Unread {
        let entry = self.entries.get(activity.channel);
        let last_read = entry.and_then(|entry| entry.last_read.as_deref());
        let unread = match (activity.last_message, last_read) {
            (None, _) => false,
            (Some(last), Some(read)) => snowflake::newer(last, read),
            (Some(last), None) => activity
                .tracked_since
                .is_some_and(|since| snowflake::millis(last).is_some_and(|sent| sent > since)),
        };
        Unread {
            channel: snowflake::id::<ChannelId>(activity.channel),
            unread,
            quiet: activity.quiet,
            mentions: entry.map_or(0, |entry| entry.mentions),
            last_read: last_read.map(snowflake::id::<MessageId>),
        }
    }

    pub(crate) fn due<'a>(&'a self, activity: &ChannelActivity<'a>) -> Option<&'a str> {
        let read = self
            .entries
            .get(activity.channel)
            .and_then(|entry| entry.last_read.as_deref());
        let newest = activity
            .last_message
            .into_iter()
            .chain(read)
            .max_by_key(|id| snowflake::value(id))?;
        let behind = read.is_none_or(|read| snowflake::newer(newest, read));
        (behind || self.has_mentions(activity.channel)).then_some(newest)
    }

    pub(crate) fn mentioned(&mut self, channel: &str) {
        self.entries.entry(channel.to_owned()).or_default().mentions += 1;
    }

    pub(crate) fn read(&mut self, channel: &str, message: Option<&str>, mentions: u32) {
        let entry = self.entries.entry(channel.to_owned()).or_default();
        if let Some(message) = message
            && entry
                .last_read
                .as_deref()
                .is_none_or(|known| !snowflake::newer(known, message))
        {
            entry.last_read = Some(message.to_owned());
        }
        entry.mentions = mentions;
    }

    pub(crate) fn acknowledged(&mut self, ack: &Acknowledged<'_>) {
        let has_caught_up = ack
            .message
            .zip(ack.last_message)
            .is_some_and(|(read, last)| !snowflake::newer(last, read));
        let mentions = ack.mentions.unwrap_or_else(|| match has_caught_up {
            true => 0,
            false => self
                .entries
                .get(ack.channel)
                .map_or(0, |entry| entry.mentions),
        });
        match ack.manual {
            true => self.rewind(ack.channel, ack.message, mentions),
            false => self.read(ack.channel, ack.message, mentions),
        }
    }

    pub(crate) fn rewind(&mut self, channel: &str, message: Option<&str>, mentions: u32) {
        let entry = self.entries.entry(channel.to_owned()).or_default();
        entry.last_read = message.map(str::to_owned);
        entry.mentions = mentions;
    }

    pub(crate) fn has_mentions(&self, channel: &str) -> bool {
        self.entries
            .get(channel)
            .is_some_and(|entry| entry.mentions > 0)
    }
}
