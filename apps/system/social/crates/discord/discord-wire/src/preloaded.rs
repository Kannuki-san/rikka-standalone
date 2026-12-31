use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use discord_core::{Folder, PrivacyChange, SpaceId, SpacePrivacy, Status};
use prost::Message;

use crate::proto::Fields;

mod privacy {
    pub(super) const RESTRICTED_GUILDS: u32 = 3;
    pub(super) const ACTIVITY_RESTRICTED: u32 = 13;
    pub(super) const JOINING_RESTRICTED: u32 = 15;
    pub(super) const REQUESTS_RESTRICTED: u32 = 16;
}

mod presence {
    pub(super) const STATUS: u32 = 1;
    pub(super) const STATUS_EXPIRES: u32 = 4;
    pub(super) const STATUS_CREATED: u32 = 5;
}

#[derive(Clone, PartialEq, Message)]
pub struct Preloaded {
    #[prost(bytes = "vec", optional, tag = "8")]
    pub privacy: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "11")]
    pub presence: Option<Vec<u8>>,
    #[prost(message, optional, tag = "12")]
    pub localization: Option<Localization>,
    #[prost(message, optional, tag = "14")]
    pub guild_folders: Option<GuildFolders>,
}

#[derive(Clone, PartialEq, Message)]
pub struct StatusSettings {
    #[prost(message, optional, tag = "1")]
    pub status: Option<StringValue>,
    #[prost(message, optional, tag = "2")]
    pub custom_status: Option<CustomStatus>,
}

#[derive(Clone, PartialEq, Message)]
pub struct CustomStatus {
    #[prost(string, tag = "1")]
    pub text: String,
    #[prost(fixed64, tag = "2")]
    pub emoji_id: u64,
    #[prost(string, tag = "3")]
    pub emoji_name: String,
    #[prost(fixed64, tag = "4")]
    pub expires_at_ms: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct Localization {
    #[prost(message, optional, tag = "1")]
    pub locale: Option<StringValue>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GuildFolders {
    #[prost(message, repeated, tag = "1")]
    pub folders: Vec<GuildFolder>,
    #[prost(fixed64, repeated, tag = "2")]
    pub guild_positions: Vec<u64>,
}

impl GuildFolders {
    pub fn folders(&self) -> Vec<Folder> {
        self.folders
            .iter()
            .map(|folder| Folder {
                id: folder.id.as_ref().map(|id| id.value.to_string()),
                name: folder
                    .name
                    .as_ref()
                    .map(|name| name.value.clone())
                    .filter(|name| !name.is_empty()),
                color: folder
                    .color
                    .as_ref()
                    .and_then(|color| u32::try_from(color.value).ok()),
                spaces: folder
                    .guild_ids
                    .iter()
                    .map(|&id| SpaceId::new(id))
                    .collect(),
            })
            .collect()
    }

    pub fn arranged(&self, folders: &[Folder]) -> Option<GuildFolders> {
        let written = folders
            .iter()
            .map(|folder| {
                let id = match &folder.id {
                    Some(id) => Some(Int64Value {
                        value: id.parse().ok()?,
                    }),
                    None => None,
                };
                Some(GuildFolder {
                    guild_ids: folder.spaces.iter().map(|space| space.get()).collect(),
                    id,
                    name: folder.name.clone().map(|value| StringValue { value }),
                    color: folder.color.map(|color| UInt64Value {
                        value: u64::from(color),
                    }),
                })
            })
            .collect::<Option<Vec<GuildFolder>>>()?;
        let guild_positions = match self.guild_positions.is_empty() {
            true => Vec::new(),
            false => written
                .iter()
                .flat_map(|folder| folder.guild_ids.iter().copied())
                .collect(),
        };
        Some(GuildFolders {
            folders: written,
            guild_positions,
        })
    }
}

#[derive(Clone, PartialEq, Message)]
pub struct GuildFolder {
    #[prost(fixed64, repeated, tag = "1")]
    pub guild_ids: Vec<u64>,
    #[prost(message, optional, tag = "2")]
    pub id: Option<Int64Value>,
    #[prost(message, optional, tag = "3")]
    pub name: Option<StringValue>,
    #[prost(message, optional, tag = "4")]
    pub color: Option<UInt64Value>,
}

#[derive(Clone, PartialEq, Message)]
pub struct StringValue {
    #[prost(string, tag = "1")]
    pub value: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct Int64Value {
    #[prost(int64, tag = "1")]
    pub value: i64,
}

#[derive(Clone, PartialEq, Message)]
pub struct UInt64Value {
    #[prost(uint64, tag = "1")]
    pub value: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Coverage {
    #[default]
    Complete,
    Partial,
}

impl Preloaded {
    pub fn decode_base64(encoded: &str) -> Preloaded {
        STANDARD
            .decode(encoded.trim())
            .ok()
            .and_then(|bytes| Preloaded::decode(bytes.as_slice()).ok())
            .unwrap_or_default()
    }

    pub fn absorb(&mut self, update: Preloaded, coverage: Coverage) {
        if coverage == Coverage::Complete {
            let folders = self.guild_folders.take();
            *self = update;
            if self
                .guild_folders
                .as_ref()
                .is_none_or(|settings| settings.folders.is_empty())
            {
                self.guild_folders = folders;
            }
            return;
        }
        if update.presence.is_some() {
            self.presence = update.presence;
        }
        if update.localization.is_some() {
            self.localization = update.localization;
        }
        if update.guild_folders.is_some() {
            self.guild_folders = update.guild_folders;
        }
        if update.privacy.is_some() {
            self.privacy = update.privacy;
        }
    }

    fn encode_base64(&self) -> String {
        STANDARD.encode(self.encode_to_vec())
    }

    pub fn space_privacy(&self, space: SpaceId) -> Option<SpacePrivacy> {
        let fields = fields_of(self.privacy.as_deref())?;
        let open = |tag: u32| !fields.fixed64s(tag).contains(&space.get());
        Some(SpacePrivacy {
            directs: open(privacy::RESTRICTED_GUILDS),
            message_requests: open(privacy::REQUESTS_RESTRICTED),
            activity: open(privacy::ACTIVITY_RESTRICTED),
            joining: open(privacy::JOINING_RESTRICTED),
        })
    }

    pub fn privacy_patch(&self, space: SpaceId, change: PrivacyChange) -> Option<String> {
        let mut fields = fields_of(self.privacy.as_deref())?;
        let (tag, allowed) = match change {
            PrivacyChange::Directs(on) => (privacy::RESTRICTED_GUILDS, on),
            PrivacyChange::MessageRequests(on) => (privacy::REQUESTS_RESTRICTED, on),
            PrivacyChange::Activity(on) => (privacy::ACTIVITY_RESTRICTED, on),
            PrivacyChange::Joining(on) => (privacy::JOINING_RESTRICTED, on),
        };
        let mut restricted: Vec<u64> = fields
            .fixed64s(tag)
            .into_iter()
            .filter(|id| *id != space.get())
            .collect();
        if !allowed {
            restricted.push(space.get());
        }
        fields.set_fixed64s(tag, &restricted);
        let patch = Preloaded {
            privacy: Some(fields.encode()),
            ..Preloaded::default()
        };
        Some(patch.encode_base64())
    }

    pub fn folders_patch(folders: GuildFolders) -> String {
        let patch = Preloaded {
            guild_folders: Some(folders),
            ..Preloaded::default()
        };
        patch.encode_base64()
    }

    pub fn folders(&self) -> Vec<Folder> {
        self.guild_folders
            .as_ref()
            .map(GuildFolders::folders)
            .unwrap_or_default()
    }

    pub fn status(&self) -> Option<Status> {
        let status = self.status_settings()?.status?;
        Some(status_named(&status.value))
    }

    fn status_settings(&self) -> Option<StatusSettings> {
        StatusSettings::decode(self.presence.as_deref()?).ok()
    }

    pub fn custom_status(&self, now_ms: i64) -> Option<CustomStatus> {
        let custom = self.status_settings()?.custom_status?;
        let live = custom.expires_at_ms == 0
            || i64::try_from(custom.expires_at_ms).is_ok_and(|expires| expires > now_ms);
        (live && (!custom.text.is_empty() || !custom.emoji_name.is_empty())).then_some(custom)
    }

    pub fn locale(&self) -> Option<&str> {
        self.localization
            .as_ref()?
            .locale
            .as_ref()
            .map(|locale| locale.value.as_str())
            .filter(|locale| !locale.is_empty())
    }

    pub fn status_patch(&self, status: Status) -> Option<String> {
        let mut fields = fields_of(self.presence.as_deref())?;
        let value = StringValue {
            value: status_name(status).to_owned(),
        };
        fields.set_bytes(presence::STATUS, value.encode_to_vec());
        fields.clear(presence::STATUS_EXPIRES);
        fields.clear(presence::STATUS_CREATED);
        let patch = Preloaded {
            presence: Some(fields.encode()),
            ..Preloaded::default()
        };
        Some(patch.encode_base64())
    }
}

fn fields_of(settings: Option<&[u8]>) -> Option<Fields> {
    match settings {
        Some(bytes) => Fields::decode(bytes),
        None => Some(Fields::default()),
    }
}

pub fn status_named(name: &str) -> Status {
    match name {
        "online" => Status::Online,
        "idle" => Status::Idle,
        "dnd" => Status::Busy,
        "invisible" => Status::Invisible,
        _ => Status::Offline,
    }
}

pub fn status_name(status: Status) -> &'static str {
    match status {
        Status::Online => "online",
        Status::Idle => "idle",
        Status::Busy => "dnd",
        Status::Invisible | Status::Offline => "invisible",
    }
}
