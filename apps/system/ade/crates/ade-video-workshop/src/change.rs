use std::ops::Range;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use ade_shaders::{ShaderOrder, ShaderSource, kept};
use ade_video_tools::{
    ClipRef, EditOrder, Frames, Needs, Provided, Source, Time, ViewOrder, compose, needs,
};
use rikka_tool::Reply;
use rikka_video_analysis::{Error, Hearing, footage};
use rikka_video_project::{ClipId, Shader, Timecode};

use crate::desk::Desk;
use crate::{Told, words};

impl Desk {
    pub(crate) fn change(&mut self, order: &EditOrder) -> Told<Reply> {
        let provided = self
            .gather(&order.name, needs(self.held()?.project(), order))
            .map_err(|refusal| format!("Nothing was changed.\n{refusal}"))?;
        let held = self.held_mut()?;
        let rate = held.project().rate();
        let composed = compose(held.project(), held.frame, order, &provided)
            .map_err(|refusal| format!("Nothing was changed.\n{refusal}"))?;
        if !held.document.commit(composed.project, &order.name) {
            return Ok(Reply::new("Nothing changed."));
        }
        let now = held.project().rate();
        if now != rate {
            held.frame = now.frames_in(rate.start_of(held.frame));
        }
        let end = held.project().end();
        let shown = composed.frame.or_else(|| composed.changed.first().copied());
        held.frame = shown.unwrap_or(held.frame).clamp(0, end.max(0));

        let mut lines = vec![format!("\"{}\" is one undo step.", order.name)];
        lines.extend(composed.notes);
        for (program, _) in &provided.shaders {
            let kept = program
                .written()
                .map(|code| kept(&self.works, &order.name, code));
            lines.extend(kept.filter(|told| !lines.contains(told)));
        }
        lines.push(format!(
            "The project now lasts {} ({end} frames).",
            Timecode::from_frame(end, now)
        ));
        lines.extend(self.keep());
        self.show(composed.changed.clone());
        let text = lines.join("\n");
        let Some(view) = order.view.as_ref().filter(|_| end > 0) else {
            return Ok(Reply::new(text));
        };
        let view = ViewOrder {
            source: Source::Program,
            frames: view.frames.clone().unwrap_or_else(|| {
                Frames::At(composed.changed.into_iter().map(Time::Frame).collect())
            }),
            width: view.width,
        };
        Ok(match self.show_frames(&view) {
            Ok(shown) => shown.prefaced(&format!("{text}\n")),
            Err(reason) => Reply::new(format!(
                "{text}\nThe change landed but is not shown: {reason}."
            )),
        })
    }

    fn gather(&mut self, name: &str, needs: Needs) -> Told<Provided> {
        let mut provided = Provided::default();
        for path in needs.paths {
            let media = footage(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            provided.media.insert(path, media);
        }
        let mut heard = Vec::new();
        for clip in needs.loudness {
            if let Some(sound) = self.hear(&clip)? {
                heard.push((clip, sound));
            }
        }
        for (clip, sound) in heard {
            provided.loudness.insert(clip, sound.loudness()?);
        }
        for program in needs.shaders {
            let compiled = program.painting()?;
            let shader = Shader {
                knobs: program.params.iter().cloned().collect(),
                seed: program.seed,
                ..Shader::new(titled(&program, name), compiled.code)
            };
            provided.shaders.push((program, shader));
        }
        Ok(provided)
    }

    /// Has a clip listened to, which goes on while other clips are asked for.
    fn hear(&mut self, clip: &ClipRef) -> Told<Option<Heard>> {
        let ClipRef::Id(id) = clip else {
            return Ok(None);
        };
        let project = Arc::clone(self.held()?.project());
        let rate = project.rate();
        let (_, found) = project
            .locate(ClipId::from_number(*id))
            .ok_or_else(|| format!("there is no clip {clip}"))?;
        let media = found
            .media()
            .and_then(|media| project.media(media))
            .ok_or_else(|| format!("{clip} is no footage"))?;
        let past = found.source_at(found.end() - 1) + 1;
        let span = rate.start_of(found.source_in())..rate.start_of(past);
        let (sender, answer) = channel();
        self.analyses()?.hearing(media.path(), move |result| {
            let _ = sender.send(result);
        });
        Ok(Some(Heard { span, answer }))
    }
}

/// The sound of a clip, once its footage is listened to.
struct Heard {
    span: Range<Duration>,
    answer: Receiver<Result<Arc<Hearing>, Arc<Error>>>,
}

impl Heard {
    fn loudness(&self) -> Told<Option<f32>> {
        let hearing = self
            .answer
            .recv()
            .map_err(|_| "the analysis stopped".to_owned())?
            .map_err(words)?;
        Ok(hearing.loudness.integrated_over(self.span.clone()))
    }
}

/// A shader goes by its file, or by the change that brought it.
fn titled(program: &ShaderOrder, change: &str) -> String {
    match &program.source {
        ShaderSource::File(file) => {
            let stem = file.file_stem().unwrap_or(file.as_os_str());
            stem.to_string_lossy().into_owned()
        }
        ShaderSource::Code(_) => change.to_owned(),
    }
}
