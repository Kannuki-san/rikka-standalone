use std::sync::Arc;
use std::time::Instant;

use glam::{Mat4, Vec2, Vec3};
use modeler_trial::{Act, Hands, Pull, Trial};
use modeler_view::{Backdrop, Bench, Guides, Piece, Shade, Stage, Staged, Workpiece, reach};
use rikka_model::{Bounds, Model, NodeId, Swing, Swings};
use rikka_renderer::Renderer;
use rikka_renderer_3d::{Camera, EditorGrid, Frame, GridColors, GridPlane};
use rikka_spatial::{ClipSpace, NdcDepth, NdcY, View, Viewport};
use rikka_sync::Mutex;
use rikka_types::{Key, KeyLocation, Modifiers, PixelSize};
use rikka_viewport::{SceneCtx, ViewportScene};

use crate::easel::{Seen, Travel};
use crate::orbit::{Look, Orbit};

const GRID: GridColors = GridColors {
    line: [128, 128, 136, 70],
    emphasis: [140, 140, 150, 120],
    axes: [[214, 76, 88, 200], [104, 190, 84, 200], [82, 128, 232, 200]],
};
const STEPS: [f32; 8] = [0.01, 0.1, 1.0, 10.0, 100.0, 1000.0, 10_000.0, 100_000.0];
const REACH: f32 = 200.0;
const TURN_PER_KEY: f32 = 24.0;

const GRASP: f32 = 18.0;
const LONGEST_GAP: f32 = 0.1;

pub(crate) type SharedScene = Arc<Mutex<Scene>>;

/// How the figure is tried out.
#[derive(Clone, Debug)]
pub(crate) struct Swaying {
    pub(crate) act: Act,
    pub(crate) is_playing: bool,
    pub(crate) hands: Hands,
    /// The swing whose guides are shown in full.
    pub(crate) chosen: Option<String>,
    pub(crate) shows_guides: bool,
}

/// Where a swinging bone is now.
#[derive(Clone, Copy, Debug)]
struct Reached {
    node: NodeId,
    ends: [Vec3; 2],
    world: Mat4,
}

/// What the pointer holds, on a plane that faces the person.
#[derive(Clone, Copy, Debug)]
struct Grabbed {
    /// The bone and the place on it in its own space, or nothing for the whole figure.
    bone: Option<(NodeId, Vec3)>,
    from: Vec3,
    facing: Vec3,
}

/// The figure that is tried out, on the thread that draws it.
#[derive(Default)]
struct Tryout {
    model: Option<Arc<Model>>,
    trial: Option<Trial>,
    swings: Swings,
    seen: Option<Instant>,
}

impl Tryout {
    fn adopt(&mut self, model: Option<Arc<Model>>) {
        self.swings = model
            .as_ref()
            .and_then(|model| model.extensions.get::<Swings>().cloned())
            .unwrap_or_default();
        self.model = model;
        let goes_on = match (&mut self.trial, &self.model) {
            (Some(trial), Some(model)) => trial.go_on_with(model).unwrap_or(false),
            _ => false,
        };
        if !goes_on {
            self.trial = None;
        }
    }

    fn run(
        &mut self,
        swaying: &Swaying,
        tuned: Option<Swing>,
        restarts: bool,
    ) -> Result<(), String> {
        let Some(model) = &self.model else {
            return Ok(());
        };
        let trial = match &mut self.trial {
            Some(trial) => trial,
            None => self.trial.insert(Trial::new(Arc::clone(model))?),
        };
        if let Some(tuned) = tuned {
            let held = self.swings.swings.iter_mut();
            if let Some(held) = held.into_iter().find(|held| held.name == tuned.name) {
                *held = Swing {
                    strands: std::mem::take(&mut held.strands),
                    colliders: std::mem::take(&mut held.colliders),
                    ..tuned
                };
                trial.tune(&self.swings)?;
            }
        }
        if restarts {
            trial.restart()?;
        }
        trial.begin(swaying.act);
        let now = Instant::now();
        let gap = self
            .seen
            .replace(now)
            .map_or(0.0, |seen| (now - seen).as_secs_f32());
        if swaying.is_playing {
            trial.pass(gap.min(LONGEST_GAP), &swaying.hands)?;
        }
        Ok(())
    }

    fn reached(&self) -> Vec<Reached> {
        let Some(trial) = &self.trial else {
            return Vec::new();
        };
        let strands = self.swings.swings.iter().flat_map(|swing| &swing.strands);
        strands
            .flat_map(|strand| {
                let nodes = strand.swinging().iter().enumerate();
                nodes.map(move |(level, node)| Reached {
                    node: *node,
                    ends: reach(trial.instance(), strand, level),
                    world: trial.instance().transform() * trial.instance().world(*node),
                })
            })
            .collect()
    }
}

/// Draws a scene. What lies on the GPU is held here alone, so that nobody who looks around waits
/// for an upload.
pub(crate) struct Drawn {
    scene: SharedScene,
    stage: Option<Stage>,
    bench: Option<Bench>,
    is_edited: bool,
    tryout: Tryout,
}

pub(crate) struct Draft {
    staged: Option<Staged>,
    piece: Option<Option<Workpiece>>,
    dress: Option<Option<Arc<Backdrop>>>,
    shade: Shade,
    pieces: Vec<Arc<Piece>>,
    camera: Camera,
    distance: f32,
    swaying: Option<Swaying>,
    tuned: Option<Swing>,
    restarts: bool,
}

#[derive(Default)]
pub(crate) struct Scene {
    wanted: Option<Staged>,
    piece: Option<Option<Workpiece>>,
    dress: Option<Option<Arc<Backdrop>>>,
    shade: Shade,
    pieces: Vec<Arc<Piece>>,
    orbit: Orbit,
    centered: Orbit,
    size: PixelSize,
    is_stale: bool,
    swaying: Option<Swaying>,
    tuned: Option<Swing>,
    restarts: bool,
    reached: Vec<Reached>,
    grabbed: Option<Grabbed>,
    trouble: Option<String>,
}

impl ViewportScene for Drawn {
    type Draft = Draft;

    fn build(&mut self, ctx: SceneCtx<'_>) -> Option<Draft> {
        self.scene.lock().draft(ctx)
    }

    fn record(&mut self, draft: Draft, renderer: &mut Renderer) -> Option<Frame> {
        if let Some(staged) = draft.staged {
            self.tryout.adopt(staged.model().cloned());
            match Stage::upload(renderer, staged) {
                Ok(stage) => {
                    if let Some(before) = self.stage.replace(stage) {
                        before.strike(renderer);
                    }
                }
                Err(error) => tracing::error!(%error, "failed to upload the model"),
            }
        }
        if let Some(piece) = &draft.piece {
            self.is_edited = piece.is_some();
        }
        if draft.piece.is_some() || draft.dress.is_some() || self.bench.is_some() {
            let piece = draft.piece.map(Option::unwrap_or_default);
            let changed = self.bench(renderer).and_then(|bench| {
                bench.shade(renderer, draft.shade)?;
                if let Some(dress) = draft.dress {
                    bench.dress(renderer, dress.as_deref())?;
                }
                for piece in &draft.pieces {
                    bench.redraw(renderer, piece)?;
                }
                piece.map_or(Ok(()), |piece| bench.lay(renderer, piece))
            });
            if let Err(error) = changed {
                tracing::error!(%error, "failed to show the edited mesh");
            }
        }
        match &draft.swaying {
            Some(swaying) => {
                let ran = self.tryout.run(swaying, draft.tuned, draft.restarts);
                let reached = self.tryout.reached();
                let mut scene = self.scene.lock();
                scene.trouble = ran.err();
                scene.reached = reached;
            }
            None => self.tryout.trial = None,
        }
        let instance = self.tryout.trial.as_ref().map(Trial::instance);
        let mut frame = self.stage.as_ref()?.frame_of(draft.camera, instance);
        if let (Some(swaying), Some(instance)) = (&draft.swaying, instance)
            && swaying.shows_guides
        {
            let chosen = swaying.chosen.as_deref();
            Guides::new(instance, &self.tryout.swings, chosen).draw(&mut frame);
        }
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
        if let Some(bench) = self.bench.as_ref().filter(|_| self.is_edited) {
            bench.draw(&mut frame);
        }
        Some(frame)
    }
}

impl Drawn {
    pub(crate) fn new(scene: SharedScene) -> Drawn {
        Drawn {
            scene,
            stage: None,
            bench: None,
            is_edited: false,
            tryout: Tryout::default(),
        }
    }

    fn bench(&mut self, renderer: &mut Renderer) -> Result<&mut Bench, String> {
        Ok(match &mut self.bench {
            Some(bench) => bench,
            None => self.bench.insert(Bench::new(renderer)?),
        })
    }
}

impl Scene {
    /// Shows another subject. A new one is looked at whole; a changed one from where the person
    /// looks already.
    pub(crate) fn want(&mut self, staged: Staged, is_new: bool) {
        self.centered = Orbit::framing(staged.bounds());
        if is_new {
            self.orbit = self.centered;
        }
        self.wanted = Some(staged);
        self.is_stale = true;
    }

    /// Shows the mesh someone edits, or none.
    pub(crate) fn edit(&mut self, piece: Option<Workpiece>) {
        self.piece = Some(piece);
        self.is_stale = true;
    }

    /// Shows a picture on the edited mesh, by its UV map.
    pub(crate) fn dress(&mut self, backdrop: Option<Arc<Backdrop>>) {
        self.dress = Some(backdrop);
        self.pieces.clear();
        self.is_stale = true;
    }

    /// Lights that picture another way.
    pub(crate) fn shade(&mut self, shade: Shade) {
        self.shade = shade;
        self.is_stale = true;
    }

    /// Changes pieces of that picture.
    pub(crate) fn redraw(&mut self, pieces: &[Arc<Piece>]) {
        self.pieces.extend_from_slice(pieces);
        self.is_stale = true;
    }

    /// Lets the figure move and swing, or stand still again.
    pub(crate) fn sway(&mut self, swaying: Option<Swaying>) {
        let held = self.swaying.as_ref().map(|held| held.hands);
        self.swaying = swaying.map(|swaying| Swaying {
            hands: Hands {
                pull: held.and_then(|held| held.pull),
                shift: held.map_or(Vec3::ZERO, |held| held.shift),
                ..swaying.hands
            },
            ..swaying
        });
        if self.swaying.is_none() {
            self.reached.clear();
            self.grabbed = None;
        }
        self.is_stale = true;
    }

    /// Lets one swing feel another way while its values are still being chosen.
    pub(crate) fn tune(&mut self, swing: Swing) {
        self.tuned = Some(swing);
        self.is_stale = true;
    }

    pub(crate) fn restart(&mut self) {
        self.restarts = true;
        self.is_stale = true;
    }

    /// Why the figure does not move, if it does not.
    pub(crate) fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    /// The place on the plane of what is held that lies under the pointer.
    fn under(&self, held: &Grabbed, at: Vec2, size: Vec2) -> Option<Vec3> {
        let ray = self.sight(size)?.pick_ray(at)?;
        let slant = ray.direction().dot(held.facing);
        let away = (held.from - ray.origin()).dot(held.facing) / slant;
        (slant.abs() > 1.0e-4 && away.is_finite() && away > 0.0).then(|| ray.at(away))
    }

    pub(crate) fn recenter(&mut self) {
        self.orbit.look_like(&self.centered);
        self.is_stale = true;
    }

    pub(crate) fn frame(&mut self, bounds: Bounds) {
        self.orbit.frame(bounds);
        self.is_stale = true;
    }

    pub(crate) fn look(&mut self, look: Look) {
        self.orbit.look(look);
        self.is_stale = true;
    }

    pub(crate) fn is_flat(&self) -> bool {
        self.orbit.is_flat()
    }

    pub(crate) fn flatten(&mut self, is_flat: bool) {
        self.orbit.flatten(is_flat);
        self.is_stale = true;
    }

    fn draft(&mut self, ctx: SceneCtx<'_>) -> Option<Draft> {
        let size = PixelSize::new(ctx.width, ctx.height);
        self.is_stale |= self.size != size || self.is_alive();
        self.size = size;
        std::mem::take(&mut self.is_stale).then(|| Draft {
            staged: self.wanted.take(),
            piece: self.piece.take(),
            dress: self.dress.take(),
            shade: self.shade,
            pieces: std::mem::take(&mut self.pieces),
            camera: self.orbit.camera(ctx.aspect()),
            distance: self.orbit.distance(),
            swaying: self.swaying.clone(),
            tuned: self.tuned.take(),
            restarts: std::mem::take(&mut self.restarts),
        })
    }

    fn press_keypad(&mut self, key: Key, held: Modifiers) -> bool {
        self.look(match (key, held.control) {
            (Key::Char('1'), false) => Look::Front,
            (Key::Char('1'), true) => Look::Back,
            (Key::Char('3'), false) => Look::Right,
            (Key::Char('3'), true) => Look::Left,
            (Key::Char('7'), false) => Look::Top,
            (Key::Char('7'), true) => Look::Bottom,
            (Key::Char('5'), _) => {
                self.flatten(!self.is_flat());
                return true;
            }
            _ => return false,
        });
        true
    }
}

/// How a camera shows places on a viewport of this size, in its own points.
pub(crate) fn sight(camera: &Camera, size: Vec2) -> Option<View> {
    let space = ClipSpace {
        y: NdcY::Down,
        depth: NdcDepth::ReversedZeroToOne,
    };
    View::new(
        camera.view_projection(),
        Viewport::new(Vec2::ZERO, size),
        space,
    )
}

impl Seen for Scene {
    fn sight(&self, size: Vec2) -> Option<View> {
        sight(&self.orbit.camera(size.x / size.y.max(1.0)), size)
    }

    fn travel(&mut self, travel: Travel, by: Vec2, size: Vec2) {
        match travel {
            Travel::Turn => self.orbit.turn(by.x, by.y),
            Travel::Pan => self.orbit.pan(by.x, by.y, size.y),
            Travel::Dolly => self.orbit.dolly(-by.y * 0.05),
        }
        self.is_stale = true;
    }

    fn is_alive(&self) -> bool {
        let swaying = self.swaying.as_ref();
        swaying.is_some_and(|swaying| swaying.is_playing)
    }

    fn grab(&mut self, at: Vec2, size: Vec2, whole: bool) -> bool {
        if !self.is_alive() {
            return false;
        }
        let Some(view) = self.sight(size) else {
            return false;
        };
        let Some(facing) = view.pick_ray(at).map(|ray| ray.direction()) else {
            return false;
        };
        if whole {
            self.grabbed = Some(Grabbed {
                bone: None,
                from: self.centered.target(),
                facing,
            });
            let grabbed = self.grabbed;
            let from = grabbed.and_then(|held| self.under(&held, at, size));
            if let (Some(held), Some(from)) = (&mut self.grabbed, from) {
                held.from = from;
            }
            return true;
        }
        let nearest = self
            .reached
            .iter()
            .filter_map(|reached| {
                let ends = reached.ends.map(|end| view.project(end));
                let [Some(head), Some(tip)] = ends else {
                    return None;
                };
                let (head, tip) = (head.position, tip.position);
                let span = tip - head;
                let along = (at - head).dot(span) / span.length_squared().max(1.0e-6);
                let along = along.clamp(0.0, 1.0);
                Some((reached, along, (head + span * along).distance(at)))
            })
            .filter(|(.., away)| *away <= GRASP)
            .min_by(|one, other| one.2.total_cmp(&other.2));
        let Some((reached, along, _)) = nearest else {
            return false;
        };
        let from = reached.ends[0].lerp(reached.ends[1], along);
        self.grabbed = Some(Grabbed {
            bone: Some((reached.node, reached.world.inverse().transform_point3(from))),
            from,
            facing,
        });
        self.haul(at, size);
        true
    }

    fn haul(&mut self, at: Vec2, size: Vec2) {
        let Some(held) = self.grabbed else {
            return;
        };
        let Some(to) = self.under(&held, at, size) else {
            return;
        };
        if let Some(swaying) = &mut self.swaying {
            match held.bone {
                Some((node, at)) => swaying.hands.pull = Some(Pull { node, at, to }),
                None => swaying.hands.shift = to - held.from,
            }
        }
    }

    fn let_go(&mut self) {
        self.grabbed = None;
        if let Some(swaying) = &mut self.swaying {
            swaying.hands.pull = None;
            swaying.hands.shift = Vec3::ZERO;
        }
    }

    fn zoom(&mut self, notches: f32, _: Vec2, _: Vec2) {
        self.orbit.dolly(notches);
        self.is_stale = true;
    }

    fn look_around(&mut self, key: Key, location: KeyLocation, held: Modifiers, _: Vec2) -> bool {
        if location == KeyLocation::Keypad && self.press_keypad(key, held) {
            return true;
        }
        match key {
            Key::ArrowLeft => self.orbit.turn(-TURN_PER_KEY, 0.0),
            Key::ArrowRight => self.orbit.turn(TURN_PER_KEY, 0.0),
            Key::ArrowUp => self.orbit.turn(0.0, -TURN_PER_KEY),
            Key::ArrowDown => self.orbit.turn(0.0, TURN_PER_KEY),
            Key::Char('+' | '=') if held == Modifiers::NONE => self.orbit.dolly(1.0),
            Key::Char('-') if held == Modifiers::NONE => self.orbit.dolly(-1.0),
            _ => return false,
        }
        self.is_stale = true;
        true
    }
}
