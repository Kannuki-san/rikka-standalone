use std::path::{Path, PathBuf};

use bilibili_api::{Bvid, Cid, Codec, Error, Result, Sound, Streams};
use rikka_types::CancelToken;
use social_download::Merge;

use crate::client::{Client, video_locator};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadPlan {
    pub mirrors: Vec<Merge>,
    pub height: u32,
}

impl Client {
    pub async fn plan_download(
        &self,
        bvid: &Bvid,
        cid: Cid,
        ceiling: Option<u32>,
        codecs: &[Codec],
    ) -> Result<DownloadPlan> {
        let info = self.play(bvid, cid).await?;
        let streams: Vec<Streams<'_>> = (0..)
            .map_while(|failed| info.streams(ceiling, codecs, Sound::Lossless, failed))
            .collect();
        let height = streams
            .first()
            .ok_or_else(|| Error::Unreadable("no downloadable stream".to_owned()))?
            .height;
        let length = Some(info.duration).filter(|length| !length.is_zero());
        Ok(DownloadPlan {
            mirrors: streams
                .into_iter()
                .map(|streams| Merge {
                    picture: video_locator(streams.picture),
                    sound: video_locator(streams.sound.unwrap_or(streams.picture)),
                    length,
                })
                .collect(),
            height,
        })
    }
}

pub fn save_download(
    plan: &DownloadPlan,
    title: &str,
    bvid: &Bvid,
    part: Option<u32>,
    folder: &Path,
    cancel: &CancelToken,
    mut progress: impl FnMut(f32),
) -> std::result::Result<PathBuf, social_download::Error> {
    let id = match part.filter(|part| *part > 1) {
        Some(part) => format!("{bvid} P{part}"),
        None => bvid.to_string(),
    };
    let stem = social_download::file_stem(title, &id);
    let mut mirrors = plan.mirrors.iter().peekable();
    loop {
        let merge = mirrors
            .next()
            .ok_or_else(|| std::io::Error::other("no downloadable stream"))?;
        match social_download::save(merge, folder, &stem, cancel, &mut progress) {
            Err(social_download::Error::Video(error)) if mirrors.peek().is_some() => {
                tracing::info!("a bilibili mirror failed, trying the next one: {error}");
            }
            saved => return saved,
        }
    }
}
