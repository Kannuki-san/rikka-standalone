use std::time::{Duration, Instant};

use rikka_video_project::Alignment;
use rikka_video_project::{Clip, ClipId, Mix, Project, Stream};

use crate::preview::Preview;
use crate::voices::{Cue, SourceLine, Voices};

const PREROLL: Duration = Duration::from_millis(1500);

#[derive(Debug, Default)]
pub struct Playback {
    voices: Voices,
    preview: Preview,
}

impl Playback {
    pub fn preview(&self) -> &Preview {
        &self.preview
    }

    pub fn is_ready(&self) -> bool {
        self.preview.is_ready()
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.voices.set_volume(volume);
    }

    pub fn halt(&mut self) {
        self.voices.silence();
    }

    pub fn reread_media(&mut self) {
        self.preview.reread_media();
        self.voices.forget_vanished();
    }

    /// Lets every clip that sounds at `frame` be heard, with `mix` for the ones being tuned.
    pub fn listen(
        &mut self,
        project: &Project,
        mix: &dyn Fn(ClipId) -> Option<Mix>,
        frame: f64,
        now: Instant,
    ) {
        let whole = frame.floor() as i64;
        let rate = project.rate();
        let sounding: Vec<Cue<'_>> = project
            .voices_at(frame)
            .into_iter()
            .filter_map(|voice| {
                let voiced = AudibleSource {
                    layer: voice.layer,
                    clip: voice.clip,
                    at: frame,
                    source: rate.time_at(voice.clip.source_position(frame)),
                    gain: voice.gain,
                };
                cue(project, mix, voiced)
            })
            .collect();
        let coming: Vec<Cue<'_>> = upcoming(project, whole)
            .map(|at| {
                project
                    .voices_at(at as f64)
                    .into_iter()
                    .filter_map(|voice| {
                        let voiced = AudibleSource {
                            layer: voice.layer,
                            clip: voice.clip,
                            at: at as f64,
                            source: rate.start_of(voice.clip.source_at(at)),
                            gain: voice.gain,
                        };
                        cue(project, mix, voiced)
                    })
                    .filter(|cue| {
                        !sounding
                            .iter()
                            .any(|source| source.strand.continues(&cue.strand))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.voices.follow(&sounding, &coming, now);
    }
}

fn upcoming(project: &Project, frame: i64) -> Option<i64> {
    let reach = project.rate().frames_in(PREROLL).max(1);
    project
        .next_change(frame, Stream::Sound)
        .filter(|at| at - frame <= reach)
}

struct AudibleSource<'a> {
    layer: usize,
    clip: &'a Clip,
    at: f64,
    source: Duration,
    gain: f32,
}

fn cue<'a>(
    project: &'a Project,
    mix: &dyn Fn(ClipId) -> Option<Mix>,
    voiced: AudibleSource<'_>,
) -> Option<Cue<'a>> {
    let AudibleSource {
        layer,
        clip,
        at,
        source,
        gain,
    } = voiced;
    let media = project.media(clip.media()?)?;
    Some(Cue {
        strand: SourceLine {
            layer,
            alignment: Alignment::for_clip(clip)?,
        },
        path: media.path(),
        source,
        level: clip.level_at(at, mix(clip.id()))?,
        gain,
    })
}
