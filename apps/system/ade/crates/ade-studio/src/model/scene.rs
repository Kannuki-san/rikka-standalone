use std::sync::Arc;
use std::time::{Duration, Instant};

use ade_model_figure::{Rehearsal, Surface};
use ade_model_view::{Mode, Moment, Shot, Spot, Stage, Staged, Subject, Trace, spot};
use ade_model_workshop::{Finding, Level, Regard};
use glam::{Mat4, Quat, Vec2, Vec3};
use rikka_app::Sender;
use rikka_physics_trial::{Act, Hands, Trial};
use rikka_renderer::Renderer;
use rikka_renderer_3d::{
    Camera, EditorGrid, Frame, GridColors, GridPlane, OverlayBatch, OverlayData, OverlayDepth,
    OverlayLines,
};
use rikka_rk3d::{Key, Pose};
use rikka_spatial::{ClipSpace, Ray, View, Viewport};
use rikka_sync::Mutex;
use rikka_types::PixelSize;
use rikka_ui::Channel;
use rikka_ui::motion::{CONFIRMATION, RIPPLE_FADE};
use rikka_viewport::{SceneCtx, ViewportScene};

use crate::model::camera::Glide;
use crate::model::watching::Watching;

const GRID: GridColors = GridColors {
    line: [128, 128, 136, 60],
    emphasis: [140, 140, 150, 100],
    axes: [[214, 76, 88, 160], [104, 190, 84, 160], [82, 128, 232, 160]],
};
const STEPS: [f32; 8] = [0.01, 0.1, 1.0, 10.0, 100.0, 1000.0, 10_000.0, 100_000.0];
const REACH: f32 = 200.0;
const LONGEST_GAP: f32 = 0.1;
const LIT: [u8; 3] = [255, 176, 46];
const WRONG: [u8; 4] = [236, 84, 96, 255];
const DOUBTFUL: [u8; 4] = [240, 190, 70, 255];
const POINTED: [u8; 4] = [80, 190, 255, 255];
const RING: usize = 28;
const FINDING_SIZE: f32 = 0.012;
const POINTED_SIZE: f32 = 0.018;
const MARK_WIDTH: f32 = 2.2;
const BEHIND: f32 = 0.35;

pub(crate) type SharedScene = Arc<Mutex<Scene>>;

struct Playing {
    rehearsal: Rehearsal,
    trial: Trial,
    act: Act,
}

pub(crate) struct Scenery {
    staged: Staged,
    subject: Subject,
    playing: Option<Playing>,
}

impl Scenery {
    pub(crate) fn new(subject: Subject, act: Option<Act>) -> Result<Scenery, String> {
        let staged = Staged::new(&subject)?;
        let playing = match (act, staged.rehearsal()) {
            (Some(act), Some(rehearsal)) => {
                let mut trial = rehearsal.trial().map_err(|error| error.to_string())?;
                trial.begin(act);
                Some(Playing {
                    rehearsal: rehearsal.clone(),
                    trial,
                    act,
                })
            }
            _ => None,
        };
        Ok(Scenery {
            staged,
            subject,
            playing,
        })
    }
}

pub(crate) struct Found {
    pub(crate) spot: Spot,
    pub(crate) outfit: Option<Key>,
    pub(crate) pose: Option<String>,
}

pub(crate) struct Pointing {
    subject: Subject,
    surfaces: Arc<Vec<Surface>>,
    stood: Option<(Pose, Mat4)>,
    ray: Ray,
}

impl Pointing {
    pub(crate) fn find(self) -> Option<Found> {
        let Pointing {
            mut subject,
            surfaces,
            stood,
            ray,
        } = self;
        let document = Arc::clone(&subject.document);
        let spot = match stood {
            Some((pose, placed)) => {
                subject.pose = Some(pose);
                let back = placed.inverse();
                let ray = Ray::new(
                    back.transform_point3(ray.origin()),
                    back.transform_vector3(ray.direction()),
                )?;
                let mut spot = spot(&document, &subject.surfaces().ok()?, &ray)?;
                spot.seen = placed.transform_point3(spot.seen);
                spot
            }
            None => spot(&document, &surfaces, &ray)?,
        };
        let is_usual = subject.outfit == document.info.default_outfit;
        Some(Found {
            spot,
            outfit: subject.outfit.filter(|_| !is_usual),
            pose: subject.pose.map(|pose| pose.name),
        })
    }
}

pub(crate) struct Drawn {
    scene: SharedScene,
    sender: Sender<Watching>,
    stage: Option<Stage>,
}

pub(crate) struct Draft {
    staged: Option<Staged>,
    trace: Arc<Trace>,
    camera: Camera,
    distance: f32,
    light: f32,
    marks: Vec<(Vec3, f32, [u8; 4])>,
}

#[derive(Default)]
pub(crate) struct Scene {
    wanted: Option<Staged>,
    trace: Arc<Trace>,
    surfaces: Arc<Vec<Surface>>,
    subject: Option<Subject>,
    playing: Option<Playing>,
    glide: Glide,
    light: Channel,
    lit_until: Option<Instant>,
    findings: Vec<(Vec3, Level)>,
    pointed: Option<Vec3>,
    size: PixelSize,
    seen: Option<Instant>,
    is_stale: bool,
}

impl ViewportScene for Drawn {
    type Draft = Draft;

    fn build(&mut self, ctx: SceneCtx<'_>) -> Option<Draft> {
        self.scene.lock().draft(ctx)
    }

    fn record(&mut self, draft: Draft, renderer: &mut Renderer) -> Option<Frame> {
        let refuse = |reason: String| {
            let refuse = move |watching: &mut Watching| watching.refused = Some(reason);
            let _ = self.sender.send(refuse);
        };
        if let Some(staged) = draft.staged {
            match Stage::upload(renderer, staged) {
                Ok(stage) => {
                    if let Some(before) = self.stage.replace(stage) {
                        before.strike(renderer);
                    }
                }
                Err(reason) => refuse(reason),
            }
        }
        let stage = self.stage.as_ref()?;
        let frame = {
            let scene = self.scene.lock();
            let playing = scene.playing.as_ref();
            let moment = playing.map(|playing| Moment::Posed(playing.trial.instance()));
            stage.frame_of(draft.camera, moment)
        };
        let mut frame = frame.map_err(refuse).ok()?;
        let [r, g, b] = LIT;
        let strength = (draft.light.clamp(0.0, 1.0) * 255.0).round() as u8;
        draft
            .trace
            .draw(&mut frame, &draft.camera, [r, g, b, strength]);
        draw_marks(&mut frame, &draft.camera, &draft.marks);
        frame.editor_grid(EditorGrid {
            plane: GridPlane::Floor,
            show_plane: true,
            axes: [true, false, true],
            aligned: false,
            steps: STEPS,
            distance: draft.distance,
            clip_end: REACH,
            line_width: 1.0,
            colors: GRID,
        });
        Some(frame)
    }
}

fn draw_marks(frame: &mut Frame, camera: &Camera, marks: &[(Vec3, f32, [u8; 4])]) {
    let turn = Quat::from_mat4(&camera.view.inverse());
    let (across, up) = (turn * Vec3::X, turn * Vec3::Y);
    let mut points = Vec::new();
    let mut colors = Vec::new();
    for &(at, size, color) in marks {
        let radius = size * camera.position().distance(at);
        let on = |step: usize| {
            let (sin, cos) = (std::f32::consts::TAU * step as f32 / RING as f32).sin_cos();
            at + (across * cos + up * sin) * radius
        };
        for step in 0..RING {
            points.extend([on(step), on(step + 1)]);
        }
        colors.resize(points.len(), color);
    }
    if points.is_empty() {
        return;
    }
    let source = frame.overlay_data(&OverlayData {
        positions: &points,
        colors: &colors,
        indices: &[],
    });
    let batch = OverlayBatch::new(source, OverlayLines::new(MARK_WIDTH));
    frame.overlay(batch.depth(OverlayDepth::Faded(BEHIND)));
}

impl Drawn {
    pub(crate) fn new(scene: SharedScene, sender: Sender<Watching>) -> Drawn {
        Drawn {
            scene,
            sender,
            stage: None,
        }
    }
}

impl Scene {
    pub(crate) fn show(&mut self, scenery: Scenery, is_first: bool) {
        let Scenery {
            staged,
            subject,
            playing,
        } = scenery;
        self.surfaces = Arc::clone(staged.surfaces());
        self.glide.measure(staged.bounds());
        if is_first {
            self.glide.whole(staged.bounds());
            self.glide.snap();
        }
        self.trace = Arc::default();
        self.pointed = None;
        self.wanted = Some(staged);
        self.subject = Some(subject);
        self.playing = playing;
        self.is_stale = true;
    }

    pub(crate) fn is_showing(&self, wanted: &Subject) -> bool {
        self.playing.is_none()
            && self.subject.as_ref().is_some_and(|shown| {
                Arc::ptr_eq(&shown.document, &wanted.document)
                    && shown.outfit == wanted.outfit
                    && shown.pose.is_none()
                    && shown.only.is_none()
                    && shown.mode == Mode::Shaded
            })
    }

    pub(crate) fn light_up(&mut self, regard: &Regard) {
        self.trace = Arc::new(Trace::of(&self.surfaces, &regard.parts));
        self.light = Channel::new(1.0);
        self.lit_until = Some(Instant::now() + CONFIRMATION);
        self.is_stale = true;
    }

    pub(crate) fn turn_to(&mut self, regard: &Regard) {
        self.glide.turn_to(regard.bounds);
        self.is_stale = true;
    }

    pub(crate) fn stand_like(&mut self, shot: &Shot) {
        self.glide.stand_like(shot);
        self.is_stale = true;
    }

    pub(crate) fn whole(&mut self) {
        let points = self.surfaces.iter().flat_map(|surface| &surface.positions);
        let bounds = rikka_model::Bounds::from_points(points.copied());
        if !bounds.is_empty() {
            self.glide.whole(bounds);
        }
        self.is_stale = true;
    }

    pub(crate) fn mark(&mut self, findings: &[Finding]) {
        let placed = findings.iter();
        self.findings = placed
            .filter_map(|finding| Some((finding.at?, finding.level())))
            .collect();
        self.is_stale = true;
    }

    pub(crate) fn mark_pointed(&mut self, at: Option<Vec3>) {
        self.pointed = at;
        self.is_stale = true;
    }

    pub(crate) fn turn(&mut self, x: f32, y: f32) {
        self.glide.turn(x, y);
        self.is_stale = true;
    }

    pub(crate) fn pan(&mut self, x: f32, y: f32, height: f32) {
        self.glide.pan(x, y, height);
        self.is_stale = true;
    }

    pub(crate) fn dolly(&mut self, notches: f32) {
        self.glide.dolly(notches);
        self.is_stale = true;
    }

    pub(crate) fn point(&self, at: Vec2, size: Vec2) -> Option<Pointing> {
        let subject = self.subject.as_ref()?;
        let camera = self.glide.camera(size.x / size.y.max(1.0));
        let sight = View::new(
            camera.view_projection(),
            Viewport::new(Vec2::ZERO, size),
            ClipSpace::VULKAN_REVERSED_Z,
        )?;
        let stood = self.playing.as_ref().map(|playing| {
            let pose = playing.rehearsal.pose(&playing.trial, playing.act);
            (pose, playing.trial.instance().transform())
        });
        Some(Pointing {
            subject: subject.clone(),
            surfaces: Arc::clone(&self.surfaces),
            stood,
            ray: sight.pick_ray(at)?,
        })
    }

    fn draft(&mut self, ctx: SceneCtx<'_>) -> Option<Draft> {
        let size = PixelSize::new(ctx.width, ctx.height);
        let now = Instant::now();
        let gap = self
            .seen
            .replace(now)
            .map_or(0.0, |seen| (now - seen).as_secs_f32());
        let elapsed = Duration::from_secs_f32(gap.min(LONGEST_GAP));
        let is_gliding = self.glide.advance(elapsed);
        self.lit_until = self.lit_until.filter(|until| now < *until);
        let lit = if self.lit_until.is_some() { 1.0 } else { 0.0 };
        self.light.advance(RIPPLE_FADE, lit, elapsed);
        let is_playing = self.play(elapsed);
        self.is_stale |= self.size != size
            || is_gliding
            || is_playing
            || self.lit_until.is_some()
            || !self.light.is_resting();
        self.size = size;
        std::mem::take(&mut self.is_stale).then(|| Draft {
            staged: self.wanted.take(),
            trace: Arc::clone(&self.trace),
            camera: self.glide.camera(ctx.aspect()),
            distance: self.glide.distance(),
            light: self.light.value,
            marks: self.marks(),
        })
    }

    fn play(&mut self, elapsed: Duration) -> bool {
        let Some(playing) = &mut self.playing else {
            return false;
        };
        match playing.trial.pass(elapsed.as_secs_f32(), &Hands::default()) {
            Ok(_) => true,
            Err(error) => {
                tracing::warn!(%error, "the figure stopped moving");
                self.playing = None;
                false
            }
        }
    }

    fn marks(&self) -> Vec<(Vec3, f32, [u8; 4])> {
        let is_resting = self.playing.is_none()
            && self
                .subject
                .as_ref()
                .is_some_and(|subject| subject.pose.is_none());
        let findings = self.findings.iter().filter(|_| is_resting);
        let findings = findings.map(|(at, level)| {
            let color = match level {
                Level::Error => WRONG,
                Level::Warning => DOUBTFUL,
            };
            (*at, FINDING_SIZE, color)
        });
        let pointed = self.pointed.map(|at| (at, POINTED_SIZE, POINTED));
        findings.chain(pointed).collect()
    }
}
