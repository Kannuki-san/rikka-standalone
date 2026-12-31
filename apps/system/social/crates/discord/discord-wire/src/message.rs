use serde::Deserialize;

use crate::channel::Channel;
use crate::flex;
use crate::guild::{Emoji, Member};
use crate::user::User;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Message {
    pub id: String,
    pub channel_id: String,
    pub guild_id: Option<String>,
    pub author: Option<User>,
    pub member: Option<Member>,
    pub content: Option<String>,
    pub timestamp: Option<String>,
    pub edited_timestamp: Option<String>,
    #[serde(rename = "type")]
    pub kind: u8,
    #[serde(deserialize_with = "flex::list")]
    pub mentions: Vec<User>,
    #[serde(deserialize_with = "flex::list")]
    pub mention_roles: Vec<String>,
    #[serde(deserialize_with = "flex::flag")]
    pub mention_everyone: bool,
    #[serde(deserialize_with = "flex::list")]
    pub attachments: Vec<Attachment>,
    pub embeds: Option<Vec<Embed>>,
    #[serde(deserialize_with = "flex::list")]
    pub sticker_items: Vec<StickerItem>,
    #[serde(deserialize_with = "flex::list")]
    pub reactions: Vec<Reaction>,
    pub message_reference: Option<Reference>,
    pub referenced_message: Option<Box<Message>>,
    #[serde(deserialize_with = "flex::list")]
    pub message_snapshots: Vec<Snapshot>,
    #[serde(deserialize_with = "flex::flag")]
    pub pinned: bool,
    pub thread: Option<Channel>,
    #[serde(deserialize_with = "flex::text")]
    pub nonce: Option<String>,
    pub flags: u64,
    pub call: Option<CallInfo>,
    pub webhook_id: Option<String>,
}

pub mod kind {
    pub const DEFAULT: u8 = 0;
    pub const RECIPIENT_ADD: u8 = 1;
    pub const RECIPIENT_REMOVE: u8 = 2;
    pub const CALL: u8 = 3;
    pub const CHANNEL_NAME_CHANGE: u8 = 4;
    pub const CHANNEL_ICON_CHANGE: u8 = 5;
    pub const CHANNEL_PINNED_MESSAGE: u8 = 6;
    pub const USER_JOIN: u8 = 7;
    pub const BOOST: u8 = 8;
    pub const BOOST_TIER_3: u8 = 11;
    pub const CHANNEL_FOLLOW_ADD: u8 = 12;
    pub const DISCOVERY_DISQUALIFIED: u8 = 14;
    pub const DISCOVERY_FINAL_WARNING: u8 = 17;
    pub const THREAD_CREATED: u8 = 18;
    pub const REPLY: u8 = 19;
    pub const CHAT_INPUT_COMMAND: u8 = 20;
    pub const THREAD_STARTER_MESSAGE: u8 = 21;
    pub const GUILD_INVITE_REMINDER: u8 = 22;
    pub const CONTEXT_MENU_COMMAND: u8 = 23;
    pub const AUTO_MODERATION_ACTION: u8 = 24;
    pub const ROLE_SUBSCRIPTION_PURCHASE: u8 = 25;
    pub const INTERACTION_PREMIUM_UPSELL: u8 = 26;
    pub const STAGE_START: u8 = 27;
    pub const STAGE_END: u8 = 28;
    pub const STAGE_SPEAKER: u8 = 29;
    pub const STAGE_TOPIC: u8 = 31;
    pub const PREMIUM_REFERRAL: u8 = 35;
    pub const INCIDENT_ALERT_MODE_ENABLED: u8 = 36;
    pub const INCIDENT_REPORT_FALSE_ALARM: u8 = 39;
    pub const DEADCHAT_REVIVE_PROMPT: u8 = 40;
    pub const GAMING_STATS_PROMPT: u8 = 42;
    pub const POLL_RESULT: u8 = 46;
    pub const CHANGELOG: u8 = 47;
    pub const CHANNEL_LINKED_TO_LOBBY: u8 = 49;
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct PinPage {
    #[serde(deserialize_with = "flex::list")]
    pub items: Vec<Pin>,
    #[serde(deserialize_with = "flex::flag")]
    pub has_more: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Pin {
    pub pinned_at: Option<String>,
    pub message: Message,
}

pub mod flags {
    pub const HAS_THREAD: u64 = 1 << 5;
    pub const SUPPRESS_NOTIFICATIONS: u64 = 1 << 12;
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub message: Message,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct CallInfo {
    pub ended_timestamp: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Reference {
    pub message_id: Option<String>,
    pub channel_id: Option<String>,
    #[serde(rename = "type")]
    pub kind: u8,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Attachment {
    pub id: String,
    pub filename: String,
    pub size: u64,
    pub url: String,
    pub proxy_url: Option<String>,
    pub content_type: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_secs: Option<f64>,
    pub description: Option<String>,
    pub flags: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Embed {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub color: Option<u32>,
    pub timestamp: Option<String>,
    pub footer: Option<EmbedFooter>,
    pub image: Option<EmbedMedia>,
    pub thumbnail: Option<EmbedMedia>,
    pub video: Option<EmbedMedia>,
    pub provider: Option<EmbedProvider>,
    pub author: Option<EmbedAuthor>,
    #[serde(deserialize_with = "flex::list")]
    pub fields: Vec<EmbedField>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct EmbedFooter {
    pub text: String,
    pub icon_url: Option<String>,
    pub proxy_icon_url: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct EmbedMedia {
    pub url: Option<String>,
    pub proxy_url: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct EmbedProvider {
    pub name: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct EmbedAuthor {
    pub name: String,
    pub url: Option<String>,
    pub icon_url: Option<String>,
    pub proxy_icon_url: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct EmbedField {
    pub name: String,
    pub value: String,
    #[serde(deserialize_with = "flex::flag")]
    pub inline: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct StickerItem {
    pub id: String,
    pub name: String,
    pub format_type: u8,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Reaction {
    pub emoji: Emoji,
    pub count: u32,
    #[serde(deserialize_with = "flex::flag")]
    pub me: bool,
    #[serde(deserialize_with = "flex::flag")]
    pub me_burst: bool,
}
