use std::path::Path;

use ade_bench::replaceable;
use ade_video_tools::{
    HistoryOrder, NewOrder, SaveOrder, ShowOrder, SubtitleFormat, SubtitlesOrder, subtitles,
};
use ade_works::WorkingFile;
use rikka_tool::Reply;
use rikka_video_project::{Document, EXTENSION, Timecode};

use crate::activity::Activity;
use crate::desk::Desk;
use crate::held::{Held, named, opened};
use crate::{Told, words};

impl Desk {
    pub(crate) fn begin(&mut self, order: &NewOrder) -> Told<Reply> {
        let file = WorkingFile::planned(&self.works, &order.name, EXTENSION, |_| false);
        self.hold(Held::new(Document::new(), file, None));
        let note = self.keep();
        self.show(Vec::new());
        self.introduced(note)
    }

    pub(crate) fn take(&mut self, path: &Path) -> Told<Reply> {
        let is_open = self
            .held()
            .is_ok_and(|held| held.file.is_at(path) || held.source.as_deref() == Some(path));
        if is_open {
            self.held_mut()?.catch_up()?;
        } else {
            let own = self
                .works
                .holds(path)
                .then(|| WorkingFile::found(path.to_owned()));
            let document = opened(path)?;
            let held = match own {
                Some(file) => Held::new(document, file, None),
                None => {
                    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                    let file = WorkingFile::planned(&self.works, &stem, EXTENSION, |_| false);
                    Held::new(document, file, Some(path.to_owned()))
                }
            };
            self.hold(held);
        }
        self.show(Vec::new());
        self.introduced(None)
    }

    fn introduced(&self, note: Option<String>) -> Told<Reply> {
        let held = self.held()?;
        let project = held.project();
        let format = project.format();
        let mut text = format!(
            "\"{}\": {}×{} at {} fps, {} long, {} clip(s).",
            held.name,
            format.width,
            format.height,
            rikka_prompt::number(project.rate().per_second()),
            Timecode::from_frame(project.end(), project.rate()),
            project.clips().count()
        );
        let offline = held.offline();
        for (id, media) in project.all_media() {
            if offline.contains(&id) {
                text.push_str(&format!(
                    "\nMissing: {}; put another file in its place with `media.replace`.",
                    media.path().display()
                ));
            }
        }
        let file = held.file.path().display();
        text.push_str(&match &held.source {
            Some(source) => format!(
                "\nChanges go to the working file {file}; {} stays as it is.",
                source.display()
            ),
            None => format!("\nEvery change is kept in {file}."),
        });
        if let Some(note) = note {
            text.push('\n');
            text.push_str(&note);
        }
        Ok(Reply::new(text))
    }

    pub(crate) fn save(&self, order: &SaveOrder) -> Told<Reply> {
        let held = self.held()?;
        if order.path == held.file.path() {
            return Err(format!(
                "{} is the working file, which holds every change already; give another path",
                order.path.display()
            ));
        }
        replaceable(&order.path, order.overwrite)?;
        rikka_video_project::save(held.project(), &order.path).map_err(words)?;
        Ok(Reply::new(format!("Saved to {}.", order.path.display())))
    }

    pub(crate) fn present(&mut self, order: &ShowOrder) -> Told<Reply> {
        let clock = self.clock()?;
        let held = self.held_mut()?;
        if let Some(at) = &order.at {
            held.frame = at.frame(&clock)?.max(0);
        }
        let frame = held.frame;
        self.tell(Activity::Presents {
            frame,
            plays: order.play,
        });
        Ok(Reply::new(format!(
            "The person sees {}{}.",
            clock.stamp(frame),
            match order.play {
                Some(true) => " and what follows, playing",
                Some(false) => ", standing still",
                None => "",
            }
        )))
    }

    pub(crate) fn write_subtitles(&self, order: &SubtitlesOrder) -> Told<Reply> {
        let format = SubtitleFormat::for_path(&order.path)?;
        let file = subtitles(self.held()?.project(), order.layer, format)?;
        replaceable(&order.path, order.overwrite)?;
        rikka_fs::replace(&order.path, &file)
            .map_err(|error| format!("{} cannot be written: {error}", order.path.display()))?;
        Ok(Reply::new(format!(
            "Wrote the captions to {}.",
            order.path.display()
        )))
    }

    pub(crate) fn travel(&mut self, order: HistoryOrder) -> Told<Reply> {
        let held = self.held_mut()?;
        let (steps, undoing) = match order {
            HistoryOrder::List(most) => return Ok(listed(&held.document, most as usize)),
            HistoryOrder::Undo(steps) => (steps, true),
            HistoryOrder::Redo(steps) => (steps, false),
        };
        let moved: Vec<String> = (0..steps)
            .map_while(|_| match undoing {
                true => held.document.undo(),
                false => held.document.redo(),
            })
            .map(|change| format!("\"{}\"", named(&change)))
            .collect();
        let (verb, done) = match undoing {
            true => ("undo", "Undid"),
            false => ("redo", "Redid"),
        };
        if moved.is_empty() {
            return Err(format!("there is nothing to {verb}"));
        }
        held.frame = held.frame.min(held.project().end());
        let mut text = format!("{done} {}.", moved.join(", "));
        if let Some(note) = self.keep() {
            text.push('\n');
            text.push_str(&note);
        }
        self.show(Vec::new());
        Ok(Reply::new(text))
    }
}

fn listed(document: &Document, most: usize) -> Reply {
    let past = document.past();
    let skipped = past.len().saturating_sub(most);
    let mut text = String::from("Latest steps, the last one undone first:");
    for change in &past[skipped..] {
        text.push_str(&format!("\n- {}", named(change)));
    }
    if past.is_empty() {
        text.push_str(" none");
    }
    if let Some(next) = document.redoable() {
        text.push_str(&format!("\nRedo would bring back: {}", named(next)));
    }
    Reply::new(text)
}
