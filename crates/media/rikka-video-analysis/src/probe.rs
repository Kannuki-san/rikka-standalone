use std::path::Path;

use rikka_media_format::Kind;
use rikka_video_project::{Media, Picture, Rate, Sound};

#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error(transparent)]
    Unreadable(#[from] std::io::Error),
    #[error("file has no video or audio stream")]
    Unsupported,
    #[error("unknown duration")]
    UnknownDuration,
    #[error("unknown frame rate")]
    UnknownFrameRate,
    #[error(transparent)]
    Video(#[from] rikka_video::Error),
    #[error(transparent)]
    Still(#[from] rikka_still::Error),
    #[error(transparent)]
    Audio(#[from] rikka_audio_decode::Error),
}

/// Reads what a file holds that a project can use.
pub fn footage(path: &Path) -> Result<Media, ProbeError> {
    std::fs::File::open(path)?;
    if rikka_still::is_still(path) {
        let (width, height) = rikka_still::dimensions(path)?;
        return Ok(Media::still(path, width, height));
    }
    match rikka_media_format::kind(path) {
        Some(Kind::Sound) => sound_only(path),
        Some(Kind::Movie) => movie(path),
        Some(Kind::Picture) | None => movie(path)
            .or_else(|_| sound_only(path))
            .map_err(|_| ProbeError::Unsupported),
    }
}

fn movie(path: &Path) -> Result<Media, ProbeError> {
    let info = rikka_video::probe(path)?;
    let sound = rikka_audio_decode::read(path).probe().ok();
    let duration = info
        .duration
        .or_else(|| sound.and_then(|sound| sound.duration))
        .ok_or(ProbeError::UnknownDuration)?;
    let picture = Picture {
        width: info.width,
        height: info.height,
        rate: Rate::measured(info.frame_rate).ok_or(ProbeError::UnknownFrameRate)?,
    };
    let media = Media::new(path, duration).with_picture(picture);
    Ok(match sound {
        Some(sound) => media.with_sound(Sound {
            sample_rate: sound.sample_rate,
            channels: sound.channels,
        }),
        None => media,
    })
}

fn sound_only(path: &Path) -> Result<Media, ProbeError> {
    let info = rikka_audio_decode::read(path).probe()?;
    let duration = info.duration.ok_or(ProbeError::UnknownDuration)?;
    Ok(Media::new(path, duration).with_sound(Sound {
        sample_rate: info.sample_rate,
        channels: info.channels,
    }))
}
