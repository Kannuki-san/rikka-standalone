use serde::Deserialize;

use crate::flex;
use crate::preloaded::Coverage;

pub mod level {
    pub const ALL: u8 = 0;
    pub const MENTIONS: u8 = 1;
    pub const NOTHING: u8 = 2;
    pub const INHERIT: u8 = 3;
}

pub mod highlights {
    pub const DEFAULT: u8 = 0;
    pub const DISABLED: u8 = 1;
    pub const ENABLED: u8 = 2;
}

pub mod notification_flags {
    pub const SEPARATE_UNREADS: u64 = 1 << 4;
    pub const MENTION_ON_ALL_MESSAGES: u64 = 1 << 5;
}

pub mod guild_flags {
    pub const UNREADS_ALL_MESSAGES: u64 = 1 << 11;
    pub const UNREADS_ONLY_MENTIONS: u64 = 1 << 12;
}

pub mod override_flags {
    pub const UNREADS_ONLY_MENTIONS: u64 = 1 << 9;
    pub const UNREADS_ALL_MESSAGES: u64 = 1 << 10;
    pub const NEW_FORUM_THREADS_OFF: u64 = 1 << 13;
    pub const NEW_FORUM_THREADS_ON: u64 = 1 << 14;
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NotificationSettings {
    #[serde(deserialize_with = "flex::number")]
    pub flags: u64,
}

fn inherit() -> u8 {
    level::INHERIT
}

fn enabled() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct GuildSettings {
    #[serde(deserialize_with = "flex::id")]
    pub guild_id: Option<String>,
    #[serde(deserialize_with = "flex::flag")]
    pub muted: bool,
    pub mute_config: Option<MuteConfig>,
    #[serde(default = "inherit")]
    pub message_notifications: u8,
    #[serde(deserialize_with = "flex::flag")]
    pub suppress_everyone: bool,
    #[serde(deserialize_with = "flex::flag")]
    pub suppress_roles: bool,
    #[serde(default = "enabled")]
    pub mobile_push: bool,
    pub notify_highlights: u8,
    #[serde(deserialize_with = "flex::flag")]
    pub hide_muted_channels: bool,
    #[serde(deserialize_with = "flex::flag")]
    pub mute_scheduled_events: bool,
    #[serde(deserialize_with = "flex::number")]
    pub flags: u64,
    #[serde(deserialize_with = "flex::list")]
    pub channel_overrides: Vec<ChannelOverride>,
}

impl Default for GuildSettings {
    fn default() -> GuildSettings {
        GuildSettings {
            guild_id: None,
            muted: false,
            mute_config: None,
            message_notifications: level::INHERIT,
            suppress_everyone: false,
            suppress_roles: false,
            mobile_push: true,
            notify_highlights: highlights::DEFAULT,
            hide_muted_channels: false,
            mute_scheduled_events: false,
            flags: 0,
            channel_overrides: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct ChannelOverride {
    pub channel_id: String,
    #[serde(deserialize_with = "flex::flag")]
    pub muted: bool,
    pub mute_config: Option<MuteConfig>,
    #[serde(default = "inherit")]
    pub message_notifications: u8,
    #[serde(deserialize_with = "flex::number")]
    pub flags: u64,
}

impl Default for ChannelOverride {
    fn default() -> ChannelOverride {
        ChannelOverride {
            channel_id: String::new(),
            muted: false,
            mute_config: None,
            message_notifications: level::INHERIT,
            flags: 0,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct MuteConfig {
    pub end_time: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ReadState {
    pub id: String,
    pub read_state_type: u8,
    #[serde(deserialize_with = "flex::id")]
    pub last_message_id: Option<String>,
    pub mention_count: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Ack {
    pub ack_type: u8,
    pub channel_id: String,
    #[serde(deserialize_with = "flex::id")]
    pub message_id: Option<String>,
    pub mention_count: Option<u32>,
    #[serde(deserialize_with = "flex::flag")]
    pub manual: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct UnreadUpdate {
    pub guild_id: Option<String>,
    #[serde(deserialize_with = "flex::list")]
    pub channel_unread_updates: Vec<ChannelUnread>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ChannelUnread {
    pub id: String,
    #[serde(deserialize_with = "flex::id")]
    pub last_message_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct SettingsProto {
    pub settings: ProtoBlob,
    #[serde(rename = "partial", deserialize_with = "coverage")]
    pub coverage: Coverage,
}

fn coverage<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Coverage, D::Error> {
    Ok(match flex::flag(deserializer)? {
        true => Coverage::Partial,
        false => Coverage::Complete,
    })
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ProtoBlob {
    #[serde(rename = "type")]
    pub kind: u8,
    pub proto: String,
}
