use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ade_video_workshop::{Activity, Folders, Shown, Work, Workshop};
use ade_watch::Watch;
use rikka_app::Sender;
use rikka_app::prelude::*;
use rikka_assist::{Documents, ToolRegistration};
use rikka_ui::ComputedImage;
use rikka_video_playback::{Direction, Playback, Transport};
use rikka_video_project::{Project, Timecode};

use crate::chrome::Doing;
use crate::following::{follow, turn};
use crate::ground::{imaging, works};
use crate::video::seat;

const ANALYSES: &str = "video-editor/analysis";
const TICK: Duration = Duration::from_millis(8);
const TICKING: &str = "video.ticking";
const LIT: &str = "video.lit";
const WALKING: &str = "video.walking";
const POINTED: &str = "video.pointed";

/// How far an export is, and its newest frame.
#[derive(Clone, Debug)]
pub(crate) struct Rendering {
    pub(crate) share: f32,
    pub(crate) picture: ComputedImage,
}

#[derive(State)]
pub(crate) struct Watching {
    seat: Option<ToolRegistration>,
    pub(crate) on_show: Option<Shown>,
    pub(crate) lit: Arc<[i64]>,
    pub(crate) rendering: Option<Rendering>,
    pub(crate) doing: Option<Doing<Work>>,
    pub(crate) refused: Option<String>,
    pub(crate) pointed: Option<Arc<str>>,
    #[untracked]
    pub(crate) playback: Playback,
    #[untracked]
    pub(crate) transport: Transport,
    #[untracked]
    is_ticking: bool,
    /// The folders of the footage and the working file, so what others write shows here at once.
    #[untracked]
    files: Watch,
}

impl std::fmt::Debug for Watching {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watching")
            .field("doing", &self.doing)
            .finish_non_exhaustive()
    }
}

fn workshop(sender: Sender<Watching>) -> Result<Workshop, String> {
    let analyses: Option<PathBuf> = rikka_dirs::Paths::resolve()
        .ok()
        .map(|paths| paths.cache_dir().join(ANALYSES));
    let folders = Folders {
        works: works()?.folder().to_path_buf(),
        analyses,
    };
    let watch = move |activity| {
        let _ = sender.send(move |watching: &mut Watching| watching.see(activity));
    };
    Workshop::open(folders, watch, imaging).map_err(|error| error.to_string())
}

impl Watching {
    pub(crate) fn new(sender: Sender<Watching>) -> Watching {
        let (workshop, refused) = match workshop(sender.clone()) {
            Ok(workshop) => (Some(workshop), None),
            Err(reason) => (None, Some(reason)),
        };
        let refresh = workshop.as_ref().map(Workshop::refresher);
        let changed = sender.clone();
        let files = follow(move || {
            if let Some(refresh) = &refresh {
                refresh();
            }
            let _ = changed.send(|watching: &mut Watching| {
                watching.playback.reread_media();
                skip_view();
            });
        });
        Watching {
            seat: workshop.and_then(|workshop| seat::seat(sender, workshop)),
            on_show: None,
            lit: Arc::default(),
            rendering: None,
            doing: None,
            refused,
            pointed: None,
            playback: Playback::default(),
            transport: Transport::default(),
            is_ticking: false,
            files,
        }
    }

    pub(crate) fn documents(&self) -> Documents {
        let shown = self.on_show.iter();
        Documents::of(shown.map(|shown| {
            let kept = Some(shown.file.clone()).filter(|file| shown.is_written && file.exists());
            (kept, shown.unwritten.is_some())
        }))
    }

    pub(crate) fn project(&self) -> Option<&Arc<Project>> {
        self.on_show.as_ref().map(|shown| &shown.project)
    }

    fn see(&mut self, activity: Activity) {
        match activity {
            Activity::Begins(work) => {
                self.rendering = None;
                self.doing = Some(Doing::begun(work));
            }
            Activity::Stands(shown) => self.stand(shown),
            Activity::Looks(frames) => self.walk(frames.into(), 0),
            Activity::Presents { frame, plays } => self.present(frame, plays),
            Activity::Renders { done, total, frame } => self.render(done, total, frame),
            Activity::Ends { is_refused } => {
                self.rendering = None;
                if let Some(doing) = &mut self.doing {
                    doing.ended(is_refused);
                }
            }
        }
    }

    fn stand(&mut self, shown: Shown) {
        self.refused = None;
        self.transport.set_rate(shown.project.rate());
        let footage = shown.project.all_media();
        let files = footage.map(|(_, media)| media.path());
        turn(&mut self.files, files.chain([shown.file.as_path()]));
        if let Some(seat) = &self.seat {
            seat.set_title(shown.name.as_str());
        }
        let (frame, changed) = (shown.frame, shown.changed.clone());
        let is_other = self
            .on_show
            .replace(shown)
            .is_none_or(|before| Some(&before.file) != self.on_show.as_ref().map(|now| &now.file));
        if is_other || !self.transport.is_playing() {
            self.place(frame);
        }
        self.light_up(changed.into());
    }

    fn light_up(&mut self, frames: Arc<[i64]>) {
        self.lit = frames;
        after_keyed(LIT, motion::CONFIRMATION * 2, |watching: &mut Watching| {
            watching.lit = Arc::default();
        });
    }

    /// Turns to the frames the agent looks at, one after another, unless the person plays.
    fn walk(&mut self, frames: Arc<[i64]>, at: usize) {
        let Some(frame) = frames.get(at).copied() else {
            return;
        };
        if self.transport.is_playing() {
            return;
        }
        self.place(frame);
        self.light_up(Arc::clone(&frames));
        if at + 1 < frames.len() {
            after_keyed(
                WALKING,
                motion::CONFIRMATION / 2,
                move |watching: &mut Watching| watching.walk(Arc::clone(&frames), at + 1),
            );
        }
    }

    fn present(&mut self, frame: i64, plays: Option<bool>) {
        self.place(frame);
        if plays == Some(true) {
            self.play();
        }
    }

    fn render(&mut self, done: u64, total: u64, frame: Option<rikka_gpu::ComputedFrame>) {
        let share = done as f32 / total.max(1) as f32;
        let rendering = self.rendering.get_or_insert_with(|| Rendering {
            share: 0.0,
            picture: ComputedImage::new(),
        });
        rendering.share = share;
        if let Some(frame) = frame {
            rendering.picture.show(frame);
        }
    }

    /// Puts the playhead somewhere, which ends the walk over the frames the agent looked at.
    fn place(&mut self, frame: i64) {
        cancel(WALKING);
        self.transport.stop();
        self.playback.halt();
        self.transport.seek(frame.max(0));
    }

    pub(crate) fn seek(&mut self, frame: i64) {
        self.place(frame);
        skip_view();
    }

    pub(crate) fn toggle(&mut self) {
        cancel(WALKING);
        match self.transport.is_playing() {
            true => {
                self.transport.stop();
                self.playback.halt();
            }
            false => self.play(),
        }
    }

    fn play(&mut self) {
        let Some(end) = self.project().map(|project| project.end()) else {
            return;
        };
        if end == 0 {
            return;
        }
        if self.transport.frame() >= end - 1 {
            self.transport.seek(0);
        }
        self.transport.shuttle(Direction::Forward);
        if !self.is_ticking {
            self.is_ticking = true;
            every_keyed(TICKING, TICK, |watching: &mut Watching| {
                watching.tick(Instant::now());
                skip_view();
            });
        }
    }

    fn tick(&mut self, now: Instant) {
        let project = self.project().cloned();
        let (Some(project), true) = (project, self.transport.is_playing()) else {
            self.is_ticking = false;
            return cancel(TICKING);
        };
        if !self.transport.is_running() {
            if !self.playback.is_ready() && !self.transport.has_waited(now) {
                return;
            }
            self.transport.run(now);
        }
        let frame = self.transport.exact(now);
        let last = project.end() - 1;
        if frame >= project.end() as f64 {
            self.transport.halt_at(last);
            self.playback.halt();
            self.is_ticking = false;
            return cancel(TICKING);
        }
        self.playback.listen(&project, &|_| None, frame, now);
    }

    pub(crate) fn point(&mut self, at: Point) {
        let Some(shown) = &self.on_show else {
            return skip_view();
        };
        let time = Timecode::from_frame(self.transport.frame(), shown.project.rate());
        let place: Arc<str> = format!("{} {time} [{:.0}, {:.0}]", shown.name, at.x, at.y).into();
        if let Some(seat) = &self.seat {
            seat.point(&*place);
        }
        self.pointed = Some(place);
        after_keyed(
            POINTED,
            motion::CONFIRMATION * 2,
            |watching: &mut Watching| watching.pointed = None,
        );
    }
}
