use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

use ade_video_tools::{
    ClipRef, Clock, ListenOrder, MediaRef, ProjectOrder, ProjectView, ShotsOrder, Source,
    describe_clip, describe_hearing, describe_media, describe_project, describe_shots,
};
use rikka_media_format::Kind;
use rikka_tool::{Image, Media as Shown, Reply};
use rikka_video_analysis::{Analyses, Hearing, Shots, footage};
use rikka_video_project::{ClipId, Media, Rate};

use crate::desk::Desk;
use crate::view::file_sheet;
use crate::{Told, words};

const MOST_SHOTS: usize = 48;
const MOST_LISTED: usize = 200;

pub(crate) struct Resolved {
    pub(crate) path: PathBuf,
    pub(crate) media: Option<Media>,
}

impl Desk {
    pub(crate) fn describe(&self, order: &ProjectOrder) -> Told<Reply> {
        let held = self.held()?;
        let project = held.project();
        if let Some(clip) = &order.clip {
            let found = match clip {
                ClipRef::Id(id) => describe_clip(project, held.frame, ClipId::from_number(*id)),
                ClipRef::Label(_) => None,
            };
            return found
                .map(Reply::new)
                .ok_or_else(|| format!("there is no clip {clip}; read the project again"));
        }
        let clock = self.clock()?;
        let span = order
            .span
            .as_ref()
            .map(|span| span.frames(&clock))
            .transpose()?;
        let view = ProjectView {
            project,
            title: &held.name,
            saved: !held.document.is_modified(),
            playhead: held.frame,
            selected: &BTreeSet::new(),
            offline: &held.offline(),
        };
        Ok(Reply::new(describe_project(&view, span)))
    }

    /// The timeline's rate, or the usual one while nothing is open.
    fn rate(&self) -> Rate {
        self.held()
            .map_or(Rate::VIDEO, |held| held.project().rate())
    }

    pub(crate) fn resolve(&self, media: &MediaRef) -> Told<Resolved> {
        let found = self
            .held()
            .ok()
            .and_then(|held| media.find(held.project()).cloned());
        match (media, found) {
            (_, Some(found)) => Ok(Resolved {
                path: found.path().to_path_buf(),
                media: Some(found),
            }),
            (MediaRef::Path(path), None) => Ok(Resolved {
                path: path.clone(),
                media: None,
            }),
            (MediaRef::Id(number), None) => Err(format!("there is no media m{number}")),
        }
    }

    pub(crate) fn examine(&mut self, paths: &[PathBuf]) -> Told<Reply> {
        let known: Vec<Media> = match self.held() {
            Ok(held) if paths.is_empty() => {
                let media = held.project().all_media();
                media.map(|(_, media)| media.clone()).collect()
            }
            _ => Vec::new(),
        };
        let analyses = self.analyses().ok();
        examined(paths, &known, self.rate(), analyses.as_deref())
    }

    pub(crate) fn find_shots(&mut self, order: &ShotsOrder) -> Told<Reply> {
        let Resolved { path, media } = self.resolve(&order.media)?;
        let media = match media {
            Some(media) => media,
            None => footage(&path).map_err(|error| format!("{}: {error}", path.display()))?,
        };
        if media.is_still() {
            return Err(format!(
                "{} is a still picture and has no shots",
                path.display()
            ));
        }
        let picture = media
            .picture()
            .ok_or_else(|| format!("{} has no picture", path.display()))?;
        let (sender, found) = channel();
        let analyses = self.analyses()?;
        analyses.shots(&path, picture.rate.per_second(), move |result| {
            let _ = sender.send(result);
        });
        let shots = found
            .recv()
            .map_err(|_| "the analysis stopped".to_owned())?
            .map_err(words)?;
        let rate = self.rate();
        let length = Duration::from_secs_f64(shots.frames as f64 / shots.rate);
        let clock = Clock::of_media(rate, rate.frames_in(length));
        let text = describe_shots(&shots, &clock);
        if !order.sheet {
            return Ok(Reply::new(text));
        }
        let sheet = shot_sheet(&path, &shots, &clock, order.width)?;
        Ok(Reply::new(text).display(Image::inline(Shown::Png, sheet)))
    }

    pub(crate) fn listen(&mut self, order: &ListenOrder) -> Told<Reply> {
        let (sender, heard) = channel::<
            rikka_video_analysis::Result<Arc<Hearing>, Arc<rikka_video_analysis::Error>>,
        >();
        let analyses = self.analyses()?;
        let hear = || {
            heard
                .recv()
                .map_err(|_| "the analysis stopped".to_owned())?
                .map_err(words)
        };
        match &order.source {
            Source::Program => {
                let project = Arc::clone(self.held()?.project());
                if project.is_empty() {
                    return Err("the timeline is empty".to_owned());
                }
                let clock = self.clock()?;
                let span = match &order.span {
                    Some(span) => span.frames(&clock)?,
                    None => 0..project.end(),
                };
                let what = format!(
                    "The program from {} to {}",
                    clock.timecode(span.start),
                    clock.timecode(span.end)
                );
                let offset = span.start;
                analyses.program(project, span, move |result| {
                    let _ = sender.send(result);
                });
                Ok(Reply::new(describe_hearing(
                    &*hear()?,
                    order,
                    &clock,
                    offset,
                    None,
                    &what,
                )))
            }
            Source::Media(media) => {
                let resolved = self.resolve(media)?;
                let rate = self.rate();
                let frames = resolved
                    .media
                    .as_ref()
                    .map_or(i64::MAX / 4, |media| media.frames(rate));
                let clock = Clock::of_media(rate, frames);
                let window = match &order.span {
                    Some(span) => {
                        let span = span.frames(&clock)?;
                        Some(rate.start_of(span.start)..rate.start_of(span.end))
                    }
                    None => None,
                };
                let what = resolved.path.display().to_string();
                analyses.hearing(&resolved.path, move |result| {
                    let _ = sender.send(result);
                });
                Ok(Reply::new(describe_hearing(
                    &*hear()?,
                    order,
                    &clock,
                    0,
                    window,
                    &what,
                )))
            }
        }
    }
}

fn shot_sheet(path: &Path, shots: &Shots, clock: &Clock, width: u32) -> Result<Vec<u8>, String> {
    let moments: Vec<(Duration, String)> = shots
        .spans()
        .iter()
        .take(MOST_SHOTS)
        .enumerate()
        .map(|(index, span)| {
            (
                span.start + (span.end - span.start) / 2,
                format!(
                    "{} · {}",
                    index + 1,
                    clock.timecode(clock.rate.frames_in(span.start))
                ),
            )
        })
        .collect();
    file_sheet(path, &moments, width).map(|(png, _)| png)
}

fn examined(
    paths: &[PathBuf],
    known: &[Media],
    rate: Rate,
    analyses: Option<&Analyses>,
) -> Told<Reply> {
    let analysed = |path: &Path| match analyses {
        Some(analyses) => {
            let mut done = Vec::new();
            if analyses.has_shots(path) {
                done.push("shots");
            }
            if analyses.has_hearing(path) {
                done.push("sound");
            }
            match done.is_empty() {
                true => String::new(),
                false => format!(" · analysed: {}", done.join(", ")),
            }
        }
        None => String::new(),
    };
    if paths.is_empty() {
        let lines: Vec<String> = known
            .iter()
            .map(|media| format!("{}{}", describe_media(media, rate), analysed(media.path())))
            .collect();
        return Ok(Reply::new(match lines.is_empty() {
            true => "The project uses no media yet.".to_owned(),
            false => format!("Media in the project:\n{}", lines.join("\n")),
        }));
    }
    let mut files = Vec::new();
    for path in paths {
        match path.is_dir() {
            true => {
                let mut found: Vec<PathBuf> = std::fs::read_dir(path)
                    .map_err(|error| format!("{} cannot be listed: {error}", path.display()))?
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                    .filter(|path| {
                        path.is_file()
                            && (rikka_still::is_still(path)
                                || matches!(
                                    rikka_media_format::kind(path),
                                    Some(Kind::Movie | Kind::Sound)
                                ))
                    })
                    .collect();
                found.sort();
                files.extend(found);
            }
            false => files.push(path.clone()),
        }
    }
    let lines: Vec<String> = files
        .iter()
        .take(MOST_LISTED)
        .map(|path| match rikka_video_analysis::footage(path) {
            Ok(media) => format!("{}{}", describe_media(&media, rate), analysed(path)),
            Err(error) => format!("{} · cannot be used: {error}", path.display()),
        })
        .collect();
    let mut text = lines.join("\n");
    if files.len() > MOST_LISTED {
        text.push_str(&format!("\n… {} files in all", files.len()));
    }
    if files.is_empty() {
        text = "No video, sound or picture files there.".to_owned();
    }
    Ok(Reply::new(text))
}
