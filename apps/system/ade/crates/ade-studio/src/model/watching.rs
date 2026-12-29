use std::sync::Arc;

use ade_model_view::{Shot, Subject};
use ade_model_workshop::{Activity, Finding, Look, Regard, Shown, Work, Workshop};
use ade_watch::Watch;
use glam::Vec2;
use rikka_app::Sender;
use rikka_app::prelude::*;
use rikka_assist::{Documents, ToolRegistration};
use rikka_physics_trial::Act;
use rikka_renderer_3d::ViewportConfig;
use rikka_rk3d::{Key as Name, ModelId};
use rikka_sync::Mutex;
use rikka_viewport::Viewport3d;

use crate::chrome::Doing;
use crate::following::{follow, turn};
use crate::ground::works;
use crate::model::scene::{Drawn, Found, Scene, Scenery, SharedScene};
use crate::model::seat;

const HISTORY: &str = "history";
const STAGING: &str = "modeler.staging";
const LOOKING: &str = "modeler.looking";
const FINDING: &str = "modeler.finding";
const POINTED: &str = "modeler.pointed";

#[derive(Clone, Debug)]
enum Aim {
    Whole,
    Regard(Regard),
    Shots(Arc<[Shot]>),
}

#[derive(State)]
pub(crate) struct Watching {
    seat: Option<ToolRegistration>,
    /// The folder of the working file, so what others write shows here at once.
    #[untracked]
    files: Watch,
    pub(crate) shown: Option<Shown>,
    pub(crate) refused: Option<String>,
    pub(crate) unwritten: Option<String>,
    pub(crate) doing: Option<Doing<Work>>,
    /// What the figure goes through while the agent looks at it.
    pub(crate) act: Option<Act>,
    pub(crate) findings: Arc<[Finding]>,
    pub(crate) is_following: bool,
    pub(crate) pointed: Option<Arc<str>>,
    pub(crate) scene: SharedScene,
    pub(crate) viewport: Viewport3d,
    aim: Aim,
    outfit: Option<Name>,
    framed: Option<ModelId>,
}

impl std::fmt::Debug for Watching {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watching")
            .field("doing", &self.doing)
            .finish_non_exhaustive()
    }
}

fn workshop(sender: Sender<Watching>) -> Result<Workshop, String> {
    let histories = works()?.place(HISTORY)?;
    let watch = move |activity| {
        let _ = sender.send(move |watching: &mut Watching| watching.see(activity));
    };
    Workshop::open(histories, watch).map_err(|error| error.to_string())
}

fn told(found: &Found) -> String {
    let Found { spot, outfit, pose } = found;
    let at = (spot.rest * 1000.0).round() / 1000.0 + glam::Vec3::ZERO;
    let mut text = format!("{} [{:.3}, {:.3}, {:.3}]", spot.part, at.x, at.y, at.z);
    if let Some(outfit) = outfit {
        text.push_str(&format!(", outfit {outfit}"));
    }
    if let Some(pose) = pose.as_deref().filter(|pose| !pose.is_empty()) {
        text.push_str(&format!(", seen in {pose}"));
    }
    text
}

impl Watching {
    pub(crate) fn new(sender: Sender<Watching>) -> Watching {
        let scene: SharedScene = Arc::new(Mutex::new(Scene::default()));
        let viewport = Viewport3d::with_config(ViewportConfig::default().identity(false));
        viewport.set_scene(Drawn::new(Arc::clone(&scene), sender.clone()));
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
            shown: None,
            refused,
            unwritten: None,
            doing: None,
            act: None,
            findings: Arc::default(),
            is_following: true,
            pointed: None,
            scene,
            viewport,
            aim: Aim::Whole,
            outfit: None,
            framed: None,
        }
    }

    pub(crate) fn documents(&self) -> Documents {
        Documents::of(
            self.shown
                .iter()
                .map(|shown| (shown.path.clone(), shown.is_modified)),
        )
    }

    fn see(&mut self, activity: Activity) {
        match activity {
            Activity::Begins(work) => {
                self.doing = Some(Doing::begun(work));
                self.act = None;
            }
            Activity::Stands { shown, changed } => self.stand(shown, changed),
            Activity::Regards(regard) => self.regard(regard),
            Activity::Looks(look) => self.look(*look),
            Activity::Finds(findings) => {
                self.scene.lock().mark(&findings);
                self.findings = findings;
            }
            Activity::Unwritten(reason) => self.unwritten = Some(reason),
            Activity::Ends { is_refused } => {
                if let Some(doing) = &mut self.doing {
                    doing.ended(is_refused);
                }
            }
        }
    }

    fn stand(&mut self, shown: Shown, changed: Option<Regard>) {
        if !shown.is_modified {
            self.unwritten = None;
        }
        turn(&mut self.files, shown.path.iter().chain(&shown.painted));
        let document = Arc::clone(&shown.document);
        let before = self.shown.replace(shown).map(|before| before.document);
        if before
            .as_ref()
            .is_some_and(|before| Arc::ptr_eq(before, &document))
        {
            return;
        }
        if let Some(seat) = &self.seat {
            seat.set_title(document.info.name.as_str());
        }
        if before.is_none_or(|before| before.info.id != document.info.id) {
            self.outfit = None;
        }
        cancel(FINDING);
        self.pointed = None;
        self.findings = Arc::default();
        self.scene.lock().mark(&[]);
        self.turn_to(changed);
        self.stage();
    }

    fn turn_to(&mut self, regard: Option<Regard>) {
        let parts = regard.iter().flat_map(|regard| regard.parts.keys());
        let mut outfits = parts.filter_map(|part| part.owner.outfit());
        if let Some(outfit) = outfits.next() {
            self.outfit = Some(outfit.clone());
        }
        self.aim = regard.map_or(Aim::Whole, Aim::Regard);
    }

    fn regard(&mut self, regard: Regard) {
        self.turn_to(Some(regard));
        let is_shown = self
            .subject()
            .is_some_and(|subject| self.scene.lock().is_showing(&subject));
        match is_shown {
            true => self.follow_aim(),
            false => self.stage(),
        }
    }

    fn subject(&self) -> Option<Subject> {
        let document = &self.shown.as_ref()?.document;
        let usual = Subject::new(Arc::clone(document));
        let outfit = self.outfit.clone();
        Some(Subject {
            outfit: outfit
                .filter(|outfit| document.outfits.contains_key(outfit))
                .or(usual.outfit),
            ..usual
        })
    }

    fn stage(&mut self) {
        cancel(LOOKING);
        if let Some(subject) = self.subject() {
            self.build(subject, None);
        }
    }

    fn look(&mut self, look: Look) {
        cancel(LOOKING);
        self.outfit.clone_from(&look.subject.outfit);
        self.aim = Aim::Shots(look.shots.into());
        self.act = look.act;
        self.build(look.subject, look.act);
    }

    fn build(&self, subject: Subject, act: Option<Act>) {
        let id = subject.document.info.id;
        spawn_blocking_keyed(
            STAGING,
            move || Scenery::new(subject, act),
            move |watching: &mut Watching, scenery| watching.staged(id, scenery),
        );
    }

    fn staged(&mut self, id: ModelId, scenery: Result<Scenery, String>) {
        match scenery {
            Ok(scenery) => {
                let is_first = self.framed.replace(id) != Some(id);
                self.refused = None;
                self.scene.lock().show(scenery, is_first);
                self.follow_aim();
            }
            Err(reason) => self.refused = Some(reason),
        }
    }

    fn follow_aim(&mut self) {
        if let Aim::Regard(regard) = &self.aim {
            self.scene.lock().light_up(regard);
        }
        if !self.is_following {
            return;
        }
        match self.aim.clone() {
            Aim::Whole => self.scene.lock().whole(),
            Aim::Regard(regard) => self.scene.lock().turn_to(&regard),
            Aim::Shots(shots) => self.walk(shots, 0),
        }
    }

    fn walk(&mut self, shots: Arc<[Shot]>, at: usize) {
        let Some(shot) = shots.get(at) else {
            return;
        };
        self.scene.lock().stand_like(shot);
        if at + 1 < shots.len() {
            after_keyed(
                LOOKING,
                motion::CONFIRMATION,
                move |watching: &mut Watching| {
                    watching.walk(Arc::clone(&shots), at + 1);
                    request_frame();
                },
            );
        }
    }

    pub(crate) fn travelled(&mut self) {
        match std::mem::replace(&mut self.is_following, false) {
            true => cancel(LOOKING),
            false => skip_view(),
        }
    }

    pub(crate) fn follow(&mut self) {
        self.is_following = true;
        self.follow_aim();
    }

    pub(crate) fn whole(&mut self) {
        self.scene.lock().whole();
        match self.is_following {
            true => self.travelled(),
            false => request_frame(),
        }
    }

    pub(crate) fn point(&mut self, at: Vec2, size: Vec2) {
        let Some(pointing) = self.scene.lock().point(at, size) else {
            return skip_view();
        };
        spawn_blocking_keyed(
            FINDING,
            move || pointing.find(),
            |watching: &mut Watching, found: Option<Found>| match found {
                Some(found) => watching.pointed_at(&found),
                None => skip_view(),
            },
        );
    }

    fn pointed_at(&mut self, found: &Found) {
        let text = told(found);
        self.scene.lock().mark_pointed(Some(found.spot.seen));
        if let Some(seat) = &self.seat {
            seat.point(text.as_str());
        }
        self.pointed = Some(text.into());
        after_keyed(POINTED, motion::CONFIRMATION * 2, Watching::forget_pointed);
    }

    pub(crate) fn forget_pointed(&mut self) {
        self.pointed = None;
        self.scene.lock().mark_pointed(None);
    }
}
