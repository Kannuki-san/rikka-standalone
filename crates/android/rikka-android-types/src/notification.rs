use std::fs::File;
use std::os::unix::fs::FileExt as _;

use rikka_android_binder::{Error, ParcelFile, Parcelable, Reader, Result, Writer};

use crate::codec::parcelables;
use crate::codecs::{Bool, Extras, Int, List, Long, Maybe, Object, Styled, Text};
use crate::intent::Unknown;
use crate::{Bundle, ParceledList, Uri};

parcelables! {
    /// A kind of notification an app has, which the person can turn off.
    NotificationChannel {
        identity: Maybe<Name>,
        name: Maybe<Name>,
        description: Maybe<Name>,
        importance: Int,
        bypasses_quiet: Bool,
        lock_screen: Int,
        sound: Maybe<Uri>,
        has_lights: Bool,
        locked_fields: Int,
        is_task_shown: Bool,
        has_vibration: Bool,
        has_badge: Bool,
        is_deleted: Bool,
        group: Maybe<Name>,
        audio: Maybe<AudioAttributes>,
        light_color: Int,
        is_blockable: Bool,
        bubbles: Int,
        original_importance: Int,
        parent: Text,
        conversation: Text,
        is_demoted: Bool,
        is_important: Bool,
        deleted_time: Long,
        is_locked_by_default: Bool,
        vibration: List<Long>,
        vibration_effect: Maybe<Unknown>,
    }

    /// A group of kinds of notifications.
    NotificationChannelGroup {
        identity: Maybe<Name>,
        name: Maybe<Name>,
        description: Maybe<Name>,
        channels: Maybe<Channels>,
        is_blocked: Bool,
        locked_fields: Int,
    }

    Name {
        text: Text,
    }

    /// Something a person can answer in a notification itself.
    RemoteInput {
        key: Text,
        label: Styled,
        choices: List<Styled>,
        flags: Int,
        edits_choices: Int,
        extras: Extras,
        types: List<Unread>,
    }

    /// Something a person can do from a notification.
    NotificationAction {
        icon: Maybe<Icon>,
        title: Styled,
        intent: Maybe<IntentTarget>,
        extras: Extras,
        inputs: List<Maybe<RemoteInput>>,
        allows_generated_replies: Bool,
        meaning: Int,
        is_contextual: Bool,
        emphasis: Int,
        style: Int,
        needs_authentication: Bool,
    }

    /// The intent others may send for an app.
    IntentTarget {
        sender: Object,
    }
}

type Unread = crate::codecs::Always<Unknown>;

/// The kinds of notifications in a group.
#[derive(Clone, Debug, Default)]
pub struct Channels(pub Vec<NotificationChannel>);

impl Parcelable for Channels {
    fn write(&self, parcel: &mut Writer) {
        parcel.string("android.content.pm.ParceledListSlice");
        ParceledList::new("android.app.NotificationChannel", &self.0).write(parcel);
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let _class = parcel.string()?;
        ParceledList::take_items(parcel).map(Self)
    }
}

/// What a sound is for.
#[derive(Clone, Debug, Default)]
pub struct AudioAttributes {
    pub usage: i32,
    pub content: i32,
    pub source: i32,
    pub flags: i32,
    pub tags: Option<String>,
    pub extras: Option<Bundle>,
}

impl AudioAttributes {
    const FLATTENS_TAGS: i32 = 1;
    const NO_BUNDLE: i32 = -1977;
    const HAS_BUNDLE: i32 = 1980;
}

impl Parcelable for AudioAttributes {
    fn write(&self, parcel: &mut Writer) {
        parcel.i32(self.usage);
        parcel.i32(self.content);
        parcel.i32(self.source);
        parcel.i32(self.flags);
        parcel.i32(Self::FLATTENS_TAGS);
        parcel.optional_string(Some(self.tags.as_deref().unwrap_or_default()));
        match &self.extras {
            Some(extras) => {
                parcel.i32(Self::HAS_BUNDLE);
                extras.write(parcel);
            }
            None => parcel.i32(Self::NO_BUNDLE),
        }
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let mut read = Self {
            usage: parcel.i32()?,
            content: parcel.i32()?,
            source: parcel.i32()?,
            flags: parcel.i32()?,
            ..Self::default()
        };
        read.tags = match parcel.i32()? & Self::FLATTENS_TAGS {
            0 => {
                let tags = parcel.list(Reader::optional_string)?;
                Some(tags.into_iter().flatten().collect::<Vec<_>>().join(";"))
            }
            _ => parcel.optional_string()?,
        };
        if parcel.i32()? == Self::HAS_BUNDLE {
            read.extras = Some(Bundle::read(parcel)?);
        }
        Ok(read)
    }
}

/// A picture in memory, as `android.graphics.Bitmap` hands it on.
#[derive(Clone, Debug)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub row_len: usize,
    pub color_type: i32,
    pub pixels: Vec<u8>,
}

impl Bitmap {
    const ALPHA_8: i32 = 1;
    const RGB_565: i32 = 2;
    const RGBA_8888: i32 = 4;
    const LONGEST_SIDE: u32 = 1 << 14;

    /// The picture as red, green, blue and alpha without holes between rows, if
    /// it has whole bytes for them.
    #[must_use]
    pub fn rgba(&self) -> Option<Vec<u8>> {
        let rows = self
            .pixels
            .chunks_exact(self.row_len)
            .take(self.height as usize);
        let width = self.width as usize;
        Some(match self.color_type {
            Self::RGBA_8888 => rows.flat_map(|row| &row[..width * 4]).copied().collect(),
            Self::ALPHA_8 => rows
                .flat_map(|row| &row[..width])
                .flat_map(|alpha| [u8::MAX, u8::MAX, u8::MAX, *alpha])
                .collect(),
            Self::RGB_565 => rows
                .flat_map(|row| row[..width * 2].as_chunks::<2>().0)
                .flat_map(|pixel| {
                    let pixel = u16::from_le_bytes(*pixel);
                    let part = |shift: u16, most: u16| {
                        ((pixel >> shift & most) * u16::from(u8::MAX) / most) as u8
                    };
                    [part(11, 0x1f), part(5, 0x3f), part(0, 0x1f), u8::MAX]
                })
                .collect(),
            _ => return None,
        })
    }

    fn bytes_of_pixel(color_type: i32) -> Option<usize> {
        match color_type {
            Self::ALPHA_8 => Some(1),
            Self::RGB_565 => Some(2),
            Self::RGBA_8888 => Some(4),
            _ => None,
        }
    }
}

impl Parcelable for Bitmap {
    fn write(&self, parcel: &mut Writer) {
        const PREMULTIPLIED: i32 = 2;
        const USUAL_DENSITY: i32 = 160;
        const IN_PLACE: i32 = 0;
        parcel.bool(false);
        parcel.i32(self.color_type);
        parcel.i32(PREMULTIPLIED);
        parcel.bytes(None);
        parcel.i32(self.width as i32);
        parcel.i32(self.height as i32);
        parcel.i32(self.row_len as i32);
        parcel.i32(USUAL_DENSITY);
        (0..2).for_each(|_| parcel.i64(0));
        parcel.i32(IN_PLACE);
        parcel.bytes(Some(&self.pixels));
        parcel.bool(false);
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        const IN_PLACE: i32 = 0;
        let _is_mutable = parcel.bool()?;
        let color_type = parcel.i32()?;
        let _alpha_type = parcel.i32()?;
        let _color_space = parcel.bytes()?;
        let side = |value: i32| {
            let side = u32::try_from(value).ok();
            side.filter(|side| *side <= Self::LONGEST_SIDE)
                .ok_or(Error::Parcel)
        };
        let (width, height) = (side(parcel.i32()?)?, side(parcel.i32()?)?);
        let row_len = usize::try_from(parcel.i32()?).map_err(|_| Error::Parcel)?;
        let _density = parcel.i32()?;
        let _identities = (parcel.i64()?, parcel.i64()?);
        let len = row_len.checked_mul(height as usize).ok_or(Error::Parcel)?;
        let is_whole = Self::bytes_of_pixel(color_type).is_none_or(|bytes| {
            row_len >= bytes * width as usize && row_len <= 8 * Self::LONGEST_SIDE as usize
        });
        if !is_whole {
            return Err(Error::Parcel);
        }
        let pixels = if parcel.i32()? == IN_PLACE {
            parcel.bytes()?.ok_or(Error::Parcel)?
        } else {
            let _len = parcel.i32()?;
            let file = parcel.optional(ParcelFile::read)?.ok_or(Error::Parcel)?;
            let file = File::from(file.0);
            let mut pixels = vec![0; len];
            file.read_exact_at(&mut pixels, 0)?;
            pixels
        };
        let has_gain_map = parcel.bool()?;
        if has_gain_map {
            return Err(Error::Parcel);
        }
        match pixels.len() >= len {
            true => Ok(Self {
                width,
                height,
                row_len,
                color_type,
                pixels,
            }),
            false => Err(Error::Parcel),
        }
    }
}

/// A picture for something, however it is given.
#[derive(Clone, Debug)]
pub enum Icon {
    Bitmap(Box<Bitmap>),
    Resource {
        package: Option<String>,
        number: i32,
    },
    /// The bytes of a file.
    Data,
    Uri(String),
}

impl Parcelable for Icon {
    fn write(&self, parcel: &mut Writer) {
        const FULL_SIZE: f32 = 0.0;
        const OVER_SOURCE: i32 = 5;
        match self {
            Self::Bitmap(bitmap) => {
                parcel.i32(1);
                bitmap.write(parcel);
            }
            Self::Resource { package, number } => {
                parcel.i32(2);
                parcel.optional_string(package.as_deref());
                parcel.i32(*number);
                parcel.bool(false);
                parcel.f32(FULL_SIZE);
            }
            Self::Data => {
                parcel.i32(3);
                (0..2).for_each(|_| parcel.i32(0));
            }
            Self::Uri(uri) => {
                parcel.i32(4);
                parcel.optional_string(Some(uri));
            }
        }
        parcel.i32(0);
        parcel.i32(OVER_SOURCE);
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let icon = match parcel.i32()? {
            1 | 5 => Self::Bitmap(Box::new(Bitmap::read(parcel)?)),
            2 => {
                let icon = Self::Resource {
                    package: parcel.optional_string()?,
                    number: parcel.i32()?,
                };
                let _is_monochrome = parcel.bool()?;
                let _inset = parcel.f32()?;
                icon
            }
            4 | 6 => Self::Uri(parcel.optional_string()?.unwrap_or_default()),
            _ => return Err(Error::Parcel),
        };
        let has_tints = parcel.bool()?;
        if has_tints {
            let states = parcel.i32()?;
            for _ in 0..states {
                parcel.list(Reader::i32)?;
            }
            parcel.list(Reader::i32)?;
        }
        let _blend_mode = parcel.i32()?;
        Ok(icon)
    }
}

/// What an app wants the person to know, as far as a desktop can show it.
#[derive(Clone, Debug, Default)]
pub struct Notification {
    pub icon: Option<Icon>,
    pub content: Option<IntentTarget>,
    pub deleted: Option<IntentTarget>,
    pub ticker: Option<String>,
    pub large_icon: Option<Icon>,
    pub flags: i32,
    pub priority: i32,
    pub category: Option<String>,
    pub group: Option<String>,
    pub extras: Bundle,
    pub actions: Vec<NotificationAction>,
}

impl Notification {
    /// Reads a notification up to what it can do. A notification that draws
    /// itself comes with instructions for that which nobody here follows, so
    /// that what is behind them stays unknown.
    pub fn read(parcel: &mut Reader) -> Result<Self> {
        let mut read = Self::default();
        match read.fill(parcel) {
            Err(error) if read.icon.is_none() => Err(error),
            _ => Ok(read),
        }
    }

    fn fill(&mut self, parcel: &mut Reader) -> Result<()> {
        let _version = parcel.i32()?;
        let _token = parcel.binder()?;
        let _times = (parcel.i64()?, parcel.i64()?);
        self.icon = parcel.optional(Icon::read)?;
        let _number = parcel.i32()?;
        self.content = parcel.optional(IntentTarget::read)?;
        self.deleted = parcel.optional(IntentTarget::read)?;
        self.ticker = parcel
            .optional(rikka_android_binder::CharSequence::read)?
            .and_then(|ticker| ticker.0);
        for _ in 0..2 {
            parcel.optional(Unknown::read)?;
        }
        self.large_icon = parcel.optional(Icon::read)?;
        let _defaults = parcel.i32()?;
        self.flags = parcel.i32()?;
        let _sound = parcel.optional(Uri::read)?;
        let _stream = parcel.i32()?;
        let _audio = parcel.optional(AudioAttributes::read)?;
        let _vibration = parcel.list(Reader::i64)?;
        let _lights = [parcel.i32()?, parcel.i32()?, parcel.i32()?];
        let _icon_level = parcel.i32()?;
        let _full_screen = parcel.optional(IntentTarget::read)?;
        self.priority = parcel.i32()?;
        self.category = parcel.string8()?;
        self.group = parcel.string8()?;
        let _sort_key = parcel.string8()?;
        self.extras = Bundle::read(parcel)?;
        let count = parcel.len()?.unwrap_or(0);
        for _ in 0..count {
            self.actions
                .extend(parcel.optional(NotificationAction::read)?);
        }
        Ok(())
    }

    /// The text of one of the names Android has for texts.
    #[must_use]
    pub fn text(&self, name: &str) -> Option<String> {
        self.extras.text(name).filter(|text| !text.is_empty())
    }
}
