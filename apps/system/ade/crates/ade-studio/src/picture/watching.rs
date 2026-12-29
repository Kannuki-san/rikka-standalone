use std::path::PathBuf;
use std::sync::Arc;

use ade_picture_tools::Rect as Area;
use ade_picture_workshop::{Activity, Work, Workshop};
use ade_watch::Watch;
use rikka_app::Sender;
use rikka_app::prelude::*;
use rikka_assist::{Documents, ToolRegistration};

use crate::chrome::Doing;
use crate::following::{follow, turn};
use crate::ground::{imaging, works};
use crate::picture::camera::Camera;
use crate::picture::frames::Frames;
use crate::picture::seat;

const LIT: &str = "picture.lit";
const POINTED: &str = "picture.pointed";

#[derive(Clone, Debug)]
pub(crate) struct OnShow {
    pub(crate) name: Arc<str>,
    pub(crate) frames: Frames,
    pub(crate) unwritten: Option<Arc<str>>,
    file: PathBuf,
    is_written: bool,
}

/// What reaches the window of the workshop's activities, with the pictures made ready on the
/// workshop's own thread.
enum Seen {
    Shows(Box<OnShow>, Option<Area>),
    Undrawn(String),
    Else(Activity),
}

#[derive(State)]
pub(crate) struct Watching {
    seat: Option<ToolRegistration>,
    /// The folder of the working file, so what others write shows here at once.
    #[untracked]
    files: Watch,
    pub(crate) on_show: Option<OnShow>,
    pub(crate) before: Option<Frames>,
    pub(crate) compares: bool,
    pub(crate) lit: Option<Area>,
    pub(crate) doing: Option<Doing<Work>>,
    pub(crate) refused: Option<String>,
    pub(crate) pointed: Option<Arc<str>>,
    pub(crate) camera: Camera,
}

impl std::fmt::Debug for Watching {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watching")
            .field("doing", &self.doing)
            .finish_non_exhaustive()
    }
}

fn prepared(activity: Activity) -> Seen {
    match activity {
        Activity::Stands(shown) => match Frames::of(&shown) {
            Ok(frames) => {
                let on_show = OnShow {
                    name: shown.name.into(),
                    frames,
                    unwritten: shown.unwritten.map(Into::into),
                    file: shown.file,
                    is_written: shown.is_written,
                };
                Seen::Shows(Box::new(on_show), shown.changed)
            }
            Err(error) => Seen::Undrawn(error.to_string()),
        },
        activity => Seen::Else(activity),
    }
}

fn workshop(sender: Sender<Watching>) -> Result<Workshop, String> {
    let watch = move |activity| {
        let seen = prepared(activity);
        let _ = sender.send(move |watching: &mut Watching| watching.see(seen));
    };
    Workshop::open(works()?.folder().to_path_buf(), watch, imaging)
        .map_err(|error| error.to_string())
}

impl Watching {
    pub(crate) fn new(sender: Sender<Watching>) -> Watching {
        let (workshop, refused) = match workshop(sender.clone()) {
            Ok(workshop) => (Some(workshop), None),
            Err(reason) => (None, Some(reason)),
        };
        let refresh = workshop.as_ref().map(Workshop::refresher);
        let files = follow(move || {
            if let Some(refresh) = &refresh {
                refresh();
            }
        });
        Watching {
            seat: workshop.and_then(|workshop| seat::seat(sender, workshop)),
            files,
            on_show: None,
            before: None,
            compares: false,
            lit: None,
            doing: None,
            refused,
            pointed: None,
            camera: Camera::default(),
        }
    }

    pub(crate) fn documents(&self) -> Documents {
        let shown = self.on_show.iter();
        Documents::of(shown.map(|shown| {
            let kept = Some(shown.file.clone()).filter(|file| shown.is_written && file.exists());
            (kept, shown.unwritten.is_some())
        }))
    }

    fn see(&mut self, seen: Seen) {
        let activity = match seen {
            Seen::Shows(on_show, changed) => return self.stand(*on_show, changed),
            Seen::Undrawn(reason) => {
                self.refused = Some(reason);
                return;
            }
            Seen::Else(activity) => activity,
        };
        match activity {
            Activity::Begins(work) => self.doing = Some(Doing::begun(work)),
            Activity::Looks(area) => self.light_up(area),
            Activity::Empties => {
                self.on_show = None;
                self.before = None;
            }
            Activity::Ends { is_refused } => {
                if let Some(doing) = &mut self.doing {
                    doing.ended(is_refused);
                }
            }
            Activity::Stands(_) => {}
        }
    }

    fn stand(&mut self, on_show: OnShow, changed: Option<Area>) {
        self.refused = None;
        self.compares = false;
        self.camera.show(on_show.frames.size);
        if let Some(seat) = &self.seat {
            seat.set_title(&*on_show.name);
        }
        turn(&mut self.files, std::iter::once(&on_show.file));
        let earlier = self.on_show.replace(on_show);
        self.before = earlier
            .filter(|earlier| {
                self.on_show.as_ref().is_some_and(|now| {
                    now.name == earlier.name && now.frames.size == earlier.frames.size
                })
            })
            .map(|earlier| earlier.frames);
        if let Some(area) = changed {
            self.light_up(area);
        }
    }

    fn light_up(&mut self, area: Area) {
        let is_whole = self.on_show.as_ref().is_some_and(|shown| {
            let size = shown.frames.size;
            area.width as f32 >= size.width && area.height as f32 >= size.height
        });
        self.lit = (!is_whole).then_some(area);
        after_keyed(LIT, motion::CONFIRMATION, |watching: &mut Watching| {
            watching.lit = None;
        });
    }

    pub(crate) fn compare(&mut self) {
        self.compares = !self.compares && self.before.is_some();
    }

    pub(crate) fn fit(&mut self) {
        self.camera.fit();
        skip_view();
    }

    pub(crate) fn point(&mut self, at: Point) {
        let Some(shown) = &self.on_show else {
            return skip_view();
        };
        let place: Arc<str> = format!("{} [{:.0}, {:.0}]", shown.name, at.x, at.y).into();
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
