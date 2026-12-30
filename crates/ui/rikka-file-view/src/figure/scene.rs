use std::sync::Arc;
use std::time::Instant;

use futures_channel::oneshot;
use rikka_model::glam::{Vec2, Vec3, Vec4};
use rikka_model::{AnimationId, Instance, Model, NodeId, Shading};
use rikka_model_gpu::{Error as UploadError, GpuModel, Prepared, Restyle};
use rikka_physics_trial::{Guides, Hands, Pull};
use rikka_renderer::{Renderer, Uploads};
use rikka_renderer_3d::{
    Frame, Light, Outline, OverlayBatch, OverlayData, OverlayDepth, OverlayLines, ShadowQuality,
    ToneMapping,
};
use rikka_spatial::{ClipSpace, View, Viewport};
use rikka_sync::Mutex;
use rikka_types::PixelSize;
use rikka_viewport::{SceneCtx, ViewportScene};

use crate::figure::orbit::Orbit;
use crate::figure::tried::{Computing, Fastened, Tried, TryoutError};
use crate::figure::tryout::{Abilities, Course, Tryout};

const LONGEST_STEP: f32 = 0.1;
const GRASP: f32 = 18.0;
const GUIDE_WIDTH: f32 = 1.6;
const GUIDE_BEHIND: f32 = 0.35;
const EDGES: Vec4 = Vec4::new(0.02, 0.03, 0.05, 0.4);

const TOON_AMBIENT: f32 = 0.1;
const TOON_KEY: f32 = 0.9;
const AMBIENT: f32 = 0.25;
const KEY: f32 = 3.0;
const FILL: f32 = 0.8;

pub(crate) type Shared = Arc<Mutex<Scene>>;

pub(crate) struct Drawn(pub(crate) Shared);

pub(crate) struct Ready {
    pub(crate) prepared: Prepared,
    pub(crate) trial: Option<Result<Tried, TryoutError>>,
}

#[derive(Clone, Copy, Debug)]
struct Grabbed {
    bone: Option<(NodeId, Vec3)>,
    from: Vec3,
    facing: Vec3,
}

pub(crate) struct Draft {
    ready: Option<Ready>,
    elapsed: f32,
    aspect: f32,
}

impl ViewportScene for Drawn {
    type Draft = Draft;

    fn build(&mut self, ctx: SceneCtx<'_>) -> Option<Draft> {
        self.0.lock().draft(ctx)
    }

    fn record(&mut self, draft: Draft, renderer: &mut Renderer) -> Option<Frame> {
        self.0.lock().record(draft, renderer)
    }
}

pub(crate) struct Scene {
    loaded: Option<LoadedModel>,
    desired: Option<Ready>,
    uploaded: Option<oneshot::Sender<()>>,
    animation: Option<usize>,
    playing: bool,
    orbit: Orbit,
    error: Option<UploadError>,
    size: PixelSize,
    drawn_at: Option<Instant>,
    dirty: bool,
    uploads: Option<Uploads>,
    compute: Option<Computing>,
    tryout: Option<Tryout>,
    hands: Hands,
    grabbed: Option<Grabbed>,
    trouble: Option<String>,
}

struct LoadedModel {
    gpu: GpuModel,
    instance: Instance,
    toon: bool,
    trial: Option<Tried>,
    edges: Option<Restyle>,
}

impl LoadedModel {
    fn shown(&self) -> &Instance {
        self.trial
            .as_ref()
            .map_or(&self.instance, |tried| tried.trial().instance())
    }
}

impl Scene {
    pub(crate) fn new() -> Self {
        Self {
            loaded: None,
            desired: None,
            uploaded: None,
            animation: None,
            playing: false,
            orbit: Orbit::default(),
            error: None,
            size: PixelSize::ZERO,
            drawn_at: None,
            dirty: true,
            uploads: None,
            compute: None,
            tryout: None,
            hands: Hands::default(),
            grabbed: None,
            trouble: None,
        }
    }

    pub(crate) fn show(&mut self, ready: Ready) -> oneshot::Receiver<()> {
        self.loaded = None;
        self.animation = None;
        self.playing = false;
        self.want(ready)
    }

    pub(crate) fn replace(
        &mut self,
        ready: Ready,
        animation: Option<usize>,
    ) -> oneshot::Receiver<()> {
        self.animation = animation;
        self.want(ready)
    }

    fn want(&mut self, ready: Ready) -> oneshot::Receiver<()> {
        let (notify, uploaded) = oneshot::channel();
        self.desired = Some(ready);
        self.uploaded = Some(notify);
        self.error = None;
        self.dirty = true;
        uploaded
    }

    pub(crate) fn play(&mut self, animation: usize) {
        self.animation = Some(animation);
        self.playing = true;
        if let Some(loaded) = &mut self.loaded {
            start(&mut loaded.instance, animation);
        }
        self.follow_tryout(0.0);
        self.dirty = true;
    }

    pub(crate) fn try_out(&mut self, tryout: Option<Tryout>) {
        let course = |tryout: &Option<Tryout>| tryout.map(|tryout| tryout.course);
        let is_turned = course(&self.tryout) != course(&tryout);
        let time = self.time();
        self.tryout = tryout;
        match tryout {
            Some(tryout) => {
                self.hands.wind = tryout.blowing();
                self.hands.gravity = tryout.gravity;
                if is_turned {
                    self.follow_tryout(time);
                }
            }
            None => {
                self.let_go();
                self.trouble = None;
                if let Some(loaded) = &mut self.loaded
                    && loaded.trial.take().is_some()
                {
                    loaded.edges = None;
                    loaded.instance.seek(time);
                    loaded.gpu.repaint();
                }
            }
        }
        self.dirty = true;
    }

    pub(crate) fn compute(&self) -> Option<Computing> {
        self.compute.clone()
    }

    pub(crate) fn fasteners(&self) -> Vec<Fastened> {
        self.loaded
            .as_ref()
            .and_then(|loaded| loaded.trial.as_ref())
            .map(Tried::fasteners)
            .unwrap_or_default()
    }

    pub(crate) fn fasten(&mut self, name: &str, closed: bool) {
        if let Some((_, tried)) = self.tried() {
            self.trouble = tried
                .fasten(name, closed)
                .err()
                .map(|error| error.to_string());
        }
        self.dirty = true;
    }

    pub(crate) fn equip(&mut self, trial: Tried) {
        let time = self.time();
        if let Some(loaded) = &mut self.loaded
            && self.tryout.is_some()
            && Arc::ptr_eq(loaded.gpu.model(), trial.trial().instance().model())
        {
            loaded.trial = Some(trial);
            loaded.gpu.repaint();
            self.follow_tryout(time);
            self.dirty = true;
        }
    }

    pub(crate) fn refuse(&mut self, reason: String) {
        self.trouble = Some(reason);
    }

    pub(crate) fn tryout(&self) -> Option<Tryout> {
        self.tryout
    }

    pub(crate) fn abilities(&self) -> Option<Abilities> {
        Some(Abilities::of(self.loaded.as_ref()?.trial.as_ref()?.trial()))
    }

    fn follow_tryout(&mut self, from: f32) {
        let animation = self.animation();
        let Some((tryout, tried)) = self.tried() else {
            return;
        };
        let begun = match (tryout.course, animation) {
            (Course::Own, Some(animation)) => tried.play(animation, from),
            (Course::Own, None) => return,
            (Course::Act(act), _) => tried.begin(act),
        };
        self.trouble = begun.err().map(|error| error.to_string());
    }

    fn tried(&mut self) -> Option<(Tryout, &mut Tried)> {
        self.tryout.zip(self.loaded.as_mut()?.trial.as_mut())
    }

    fn animation(&self) -> Option<AnimationId> {
        self.loaded
            .as_ref()?
            .instance
            .model()
            .animation_id(self.animation?)
    }

    pub(crate) fn restart(&mut self) {
        if let Some((_, trial)) = self.tried() {
            self.trouble = trial.restart().err().map(|error| error.to_string());
        }
        self.dirty = true;
    }

    pub(crate) fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    fn sight(&self, size: Vec2) -> Option<View> {
        let camera = self.orbit.camera(size.x / size.y.max(1.0));
        View::new(
            camera.view_projection(),
            Viewport::new(Vec2::ZERO, size),
            ClipSpace::VULKAN_REVERSED_Z,
        )
    }

    fn under(&self, held: &Grabbed, at: Vec2, size: Vec2) -> Option<Vec3> {
        let ray = self.sight(size)?.pick_ray(at)?;
        let slant = ray.direction().dot(held.facing);
        let away = (held.from - ray.origin()).dot(held.facing) / slant;
        (slant.abs() > 1.0e-4 && away.is_finite() && away > 0.0).then(|| ray.at(away))
    }

    pub(crate) fn grab(&mut self, at: Vec2, size: Vec2, whole: bool) -> bool {
        let grabbed = match whole {
            true => self.grab_figure(at, size),
            false => self.grab_bone(at, size),
        };
        self.grabbed = grabbed;
        self.haul(at, size);
        grabbed.is_some()
    }

    fn grab_figure(&self, at: Vec2, size: Vec2) -> Option<Grabbed> {
        let loaded = self.loaded.as_ref()?;
        loaded.trial.as_ref()?;
        let held = Grabbed {
            bone: None,
            from: loaded.shown().bounds().center(),
            facing: self.sight(size)?.pick_ray(at)?.direction(),
        };
        let from = self.under(&held, at, size)?;
        Some(Grabbed { from, ..held })
    }

    fn grab_bone(&self, at: Vec2, size: Vec2) -> Option<Grabbed> {
        let trial = self.loaded.as_ref()?.trial.as_ref()?.trial();
        let view = self.sight(size)?;
        let eye = self.orbit.camera(size.x / size.y.max(1.0)).position();
        let near: Vec<_> = trial
            .reached()
            .filter_map(|reached| {
                let [Some(head), Some(tip)] = reached.ends.map(|end| view.project(end)) else {
                    return None;
                };
                let (head, tip) = (head.position, tip.position);
                let span = tip - head;
                let along = (at - head).dot(span) / span.length_squared().max(1.0e-6);
                let along = along.clamp(0.0, 1.0);
                let place = reached.ends[0].lerp(reached.ends[1], along);
                Some((reached, place, (head + span * along).distance(at)))
            })
            .filter(|(.., away)| *away <= GRASP)
            .collect();
        let least = near.iter().map(|(.., away)| *away).reduce(f32::min)?;
        let (reached, from, _) = near
            .into_iter()
            .filter(|(.., away)| *away <= least + GRASP * 0.5)
            .min_by(|(_, one, _), (_, other, _)| {
                eye.distance(*one).total_cmp(&eye.distance(*other))
            })?;
        Some(Grabbed {
            bone: Some((reached.node, reached.world.inverse().transform_point3(from))),
            from,
            facing: view.pick_ray(at)?.direction(),
        })
    }

    pub(crate) fn haul(&mut self, at: Vec2, size: Vec2) {
        let Some(held) = self.grabbed else {
            return;
        };
        let Some(to) = self.under(&held, at, size) else {
            return;
        };
        match held.bone {
            Some((node, at)) => self.hands.pull = Some(Pull { node, at, to }),
            None => self.hands.shift = to - held.from,
        }
    }

    pub(crate) fn let_go(&mut self) {
        self.grabbed = None;
        self.hands.pull = None;
        self.hands.shift = Vec3::ZERO;
    }

    pub(crate) fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
        if let Some(tryout) = &mut self.tryout {
            tryout.is_playing = playing;
        }
        if let Some(loaded) = &mut self.loaded {
            match playing && loaded.instance.player().duration() > 0.0 {
                true => loaded.instance.player_mut().resume(),
                false => loaded.instance.player_mut().pause(),
            }
        }
        self.dirty = true;
    }

    pub(crate) fn is_playing(&self) -> bool {
        match (&self.tryout, &self.loaded) {
            (Some(tryout), Some(_)) => tryout.is_playing,
            (None, Some(loaded)) => loaded.instance.player().is_playing(),
            (_, None) => self.playing,
        }
    }

    pub(crate) fn time(&self) -> f32 {
        self.loaded
            .as_ref()
            .map_or(0.0, |loaded| loaded.shown().player().time())
    }

    pub(crate) fn duration(&self) -> Option<f32> {
        if let Some(tryout) = &self.tryout
            && tryout.course != Course::Own
        {
            return None;
        }
        self.loaded
            .as_ref()
            .map(|loaded| loaded.instance.player().duration())
            .filter(|duration| *duration > 0.0)
    }

    pub(crate) fn seek(&mut self, time: f32) {
        if self
            .loaded
            .as_ref()
            .is_some_and(|loaded| loaded.trial.is_some())
        {
            self.follow_tryout(time);
            self.dirty = true;
            return;
        }
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        loaded.instance.player_mut().seek(time);
        loaded.instance.advance(0.0);
        self.dirty = true;
    }

    pub(crate) fn turn(&mut self, x: f32, y: f32) {
        self.orbit.turn(x, y);
        self.dirty = true;
    }

    pub(crate) fn pan(&mut self, x: f32, y: f32, height: f32) {
        self.orbit.pan(x, y, height);
        self.dirty = true;
    }

    pub(crate) fn dolly(&mut self, notches: f32) {
        self.orbit.dolly(notches);
        self.dirty = true;
    }

    pub(crate) fn recenter(&mut self) {
        if let Some(loaded) = &self.loaded {
            self.orbit = Orbit::framing(loaded.shown().bounds());
        }
        self.dirty = true;
    }

    pub(crate) fn model(&self) -> Option<Arc<Model>> {
        self.loaded
            .as_ref()
            .map(|loaded| Arc::clone(loaded.gpu.model()))
    }

    pub(crate) fn error(&self) -> Option<&UploadError> {
        self.error.as_ref()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.loaded.is_none() && self.desired.is_none()
    }

    pub(crate) fn uploads(&self) -> Option<Uploads> {
        self.uploads.clone()
    }

    fn draft(&mut self, ctx: SceneCtx<'_>) -> Option<Draft> {
        let aspect = ctx.aspect();
        self.uploads.get_or_insert_with(|| ctx.uploads.clone());
        self.compute
            .get_or_insert_with(|| ctx.gpu.compute().map_err(|error| error.to_string()));
        let size = PixelSize::new(ctx.width, ctx.height);
        if self.size != size {
            self.size = size;
            self.dirty = true;
        }
        let elapsed = self.elapsed();
        if let Some(ready) = self.desired.take() {
            return Some(Draft {
                ready: Some(ready),
                elapsed,
                aspect,
            });
        }
        self.advance(elapsed).then_some(Draft {
            ready: None,
            elapsed,
            aspect,
        })
    }

    fn advance(&mut self, elapsed: f32) -> bool {
        let Some(loaded) = self.loaded.as_mut() else {
            return false;
        };
        if let (Some(tryout), Some(trial)) = (&mut self.tryout, &mut loaded.trial) {
            if tryout.is_playing {
                if let Err(error) = trial.pass(elapsed, &self.hands) {
                    self.trouble = Some(error.to_string());
                    tryout.is_playing = false;
                }
                self.dirty = true;
            }
        } else if loaded.instance.player().is_playing() {
            loaded.instance.advance(elapsed);
            self.dirty = true;
        }
        std::mem::take(&mut self.dirty)
    }

    fn record(&mut self, draft: Draft, renderer: &mut Renderer) -> Option<Frame> {
        let frame = self.framed(draft, renderer);
        if self.desired.is_none()
            && let Some(notify) = self.uploaded.take()
        {
            let _ = notify.send(());
        }
        frame
    }

    fn framed(&mut self, draft: Draft, renderer: &mut Renderer) -> Option<Frame> {
        if let Some(ready) = draft.ready {
            self.upload(renderer, ready);
            if !self.advance(draft.elapsed) {
                return None;
            }
        }
        let Self {
            loaded,
            orbit,
            error,
            tryout,
            trouble,
            ..
        } = self;
        let loaded = loaded.as_mut()?;
        if let Err(refused) = loaded.gpu.refresh_materials(renderer, loaded.shown()) {
            *error = Some(refused);
        }
        let mut frame = Frame::new(orbit.camera(draft.aspect));
        light(&mut frame, loaded.toon);
        frame.outline(Outline {
            enabled: false,
            ..Outline::default()
        });
        let hung = match loaded.trial.as_ref().map(|tried| tried.drape(&mut frame)) {
            Some(Ok(hung)) => hung,
            Some(Err(refused)) => {
                *trouble = Some(refused.to_string());
                Vec::new()
            }
            None => Vec::new(),
        };
        let mut drawing = loaded.gpu.drawing(loaded.shown());
        for (node, drape) in hung {
            drawing = drawing.drape(node, drape);
        }
        drawing.draw_into(&mut frame);
        if let Some(tryout) = tryout {
            if tryout.shows_edges && loaded.edges.is_none() {
                match loaded.gpu.wireframe(renderer, EDGES) {
                    Ok(edges) => loaded.edges = Some(edges),
                    Err(refused) => *error = Some(refused),
                }
            }
            if let Some(edges) = loaded.edges.as_ref().filter(|_| tryout.shows_edges) {
                let drawing = loaded.gpu.drawing(loaded.shown());
                drawing.restyled(edges).draw_into(&mut frame);
            }
            if let Some(trial) = &loaded.trial {
                draw_guides(&mut frame, &Guides::new(trial.trial(), tryout.aids));
            }
        }
        Some(frame)
    }

    fn upload(&mut self, renderer: &mut Renderer, ready: Ready) {
        let Ready { prepared, trial } = ready;
        let toon = prepared
            .model()
            .materials
            .iter()
            .any(|material| matches!(material.shading, Shading::Toon(_)));
        let gpu = match GpuModel::upload_prepared(renderer, prepared) {
            Ok(gpu) => gpu,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let playing = self.is_playing();
        let resumed_at = self.loaded.as_ref().map(|_| self.time());
        let before = self.loaded.take().and_then(|loaded| loaded.trial);
        let trial = match trial.filter(|_| self.tryout.is_some()) {
            Some(Ok(trial)) => trial.following(before),
            Some(Err(error)) => {
                self.trouble = Some(error.to_string());
                None
            }
            None => None,
        };
        self.let_go();
        let mut instance = gpu.instance();
        if let Some(animation) = self.animation {
            start(&mut instance, animation);
            if let Some(time) = resumed_at {
                instance.player_mut().seek(time);
                instance.advance(0.0);
            }
            if !playing {
                instance.player_mut().pause();
            }
        }
        if resumed_at.is_none() {
            self.orbit = Orbit::framing(instance.bounds());
        }
        self.loaded = Some(LoadedModel {
            gpu,
            instance,
            toon,
            trial,
            edges: None,
        });
        self.follow_tryout(resumed_at.unwrap_or(0.0));
        self.dirty = true;
    }

    fn elapsed(&mut self) -> f32 {
        let now = Instant::now();
        let elapsed = self
            .drawn_at
            .map_or(0.0, |before| now.duration_since(before).as_secs_f32());
        self.drawn_at = Some(now);
        elapsed.min(LONGEST_STEP)
    }
}

impl std::fmt::Debug for Scene {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scene")
            .field("loaded", &self.loaded.is_some())
            .field("animation", &self.animation)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

fn draw_guides(frame: &mut Frame, guides: &Guides) {
    if guides.points().is_empty() {
        return;
    }
    let source = frame.overlay_data(&OverlayData {
        positions: guides.points(),
        colors: guides.colors(),
        indices: &[],
    });
    let batch = OverlayBatch::new(source, OverlayLines::new(GUIDE_WIDTH));
    frame.overlay(batch.depth(OverlayDepth::Faded(GUIDE_BEHIND)));
}

fn start(instance: &mut Instance, animation: usize) {
    let Some(animation_id) = instance.model().animation_id(animation) else {
        return;
    };
    instance.play(animation_id);
    instance.advance(0.0);
    if instance.player().duration() <= 0.0 {
        instance.player_mut().pause();
    }
}

fn light(frame: &mut Frame, toon: bool) {
    if toon {
        frame
            .tone_mapping(ToneMapping::Clamp)
            .ambient(Vec3::splat(TOON_AMBIENT))
            .light(
                Light::directional(Vec3::new(-0.35, -0.6, -0.7))
                    .intensity(TOON_KEY)
                    .shadow(ShadowQuality::None),
            );
        return;
    }
    frame
        .ambient(Vec3::splat(AMBIENT))
        .light(
            Light::directional(Vec3::new(-0.4, -0.9, -0.5))
                .intensity(KEY)
                .shadow(ShadowQuality::Medium),
        )
        .light(
            Light::directional(Vec3::new(0.6, -0.2, 0.5))
                .intensity(FILL)
                .shadow(ShadowQuality::None),
        );
}
