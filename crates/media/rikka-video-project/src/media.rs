use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::rate::Rate;

/// How long a still picture lasts at most, and how long when nobody says.
const STILL: Duration = Duration::from_secs(60 * 60);
const STILL_USUAL: Duration = Duration::from_secs(5);

const RESEMBLANCE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MediaId(pub(crate) u64);

impl MediaId {
    #[must_use]
    pub fn from_number(number: u64) -> MediaId {
        MediaId(number)
    }

    #[must_use]
    pub fn number(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stream {
    Picture,
    Sound,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Streams {
    #[default]
    Both,
    Picture,
    Sound,
}

impl Streams {
    #[must_use]
    pub fn includes(self, stream: Stream) -> bool {
        match (self, stream) {
            (Streams::Both, _)
            | (Streams::Picture, Stream::Picture)
            | (Streams::Sound, Stream::Sound) => true,
            (Streams::Picture, Stream::Sound) | (Streams::Sound, Stream::Picture) => false,
        }
    }

    #[must_use]
    pub fn only(stream: Stream) -> Streams {
        match stream {
            Stream::Picture => Streams::Picture,
            Stream::Sound => Streams::Sound,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rate: Rate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sound {
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Media {
    path: PathBuf,
    duration: Duration,
    picture: Option<Picture>,
    sound: Option<Sound>,
    is_still: bool,
}

impl Media {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>, duration: Duration) -> Media {
        Media {
            path: path.into(),
            duration,
            picture: None,
            sound: None,
            is_still: false,
        }
    }

    /// A still picture, which lasts as long as it is asked to.
    #[must_use]
    pub fn still(path: impl Into<PathBuf>, width: u32, height: u32) -> Media {
        Media {
            is_still: true,
            ..Media::new(path, STILL).with_picture(Picture {
                width,
                height,
                rate: Rate::VIDEO,
            })
        }
    }

    #[must_use]
    pub fn is_still(&self) -> bool {
        self.is_still
    }

    #[must_use]
    pub fn with_picture(mut self, picture: Picture) -> Media {
        self.picture = Some(picture);
        self
    }

    #[must_use]
    pub fn with_sound(mut self, sound: Sound) -> Media {
        self.sound = Some(sound);
        self
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn name(&self) -> String {
        self.path.file_name().map_or_else(
            || self.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    #[must_use]
    pub fn duration(&self) -> Duration {
        self.duration
    }

    #[must_use]
    pub fn frames(&self, rate: Rate) -> i64 {
        rate.frames_in(self.duration)
    }

    /// How many frames it takes up when nothing else is said.
    #[must_use]
    pub fn usual_frames(&self, rate: Rate) -> i64 {
        match self.is_still {
            true => rate.frames_in(STILL_USUAL),
            false => self.frames(rate),
        }
    }

    #[must_use]
    pub fn picture(&self) -> Option<Picture> {
        self.picture
    }

    #[must_use]
    pub fn sound(&self) -> Option<Sound> {
        self.sound
    }

    #[must_use]
    pub fn offers(&self, streams: Streams) -> bool {
        [Stream::Picture, Stream::Sound]
            .into_iter()
            .any(|stream| streams.includes(stream) && self.has(stream))
    }

    #[must_use]
    pub fn has(&self, stream: Stream) -> bool {
        match stream {
            Stream::Picture => self.picture.is_some(),
            Stream::Sound => self.sound.is_some(),
        }
    }

    #[must_use]
    pub fn resembles(&self, other: &Media) -> bool {
        let sized = |media: &Media| media.picture.map(|picture| (picture.width, picture.height));
        sized(self) == sized(other)
            && self.is_still == other.is_still
            && self.sound.is_some() == other.sound.is_some()
            && self.duration.abs_diff(other.duration) <= RESEMBLANCE
    }
}
