use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::IoSlice;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use rikka_android_binder::{Binder, Writer};
use rikka_android_desktop::{Contents, Dmabuf, Piece, Released, Transform};
use rikka_android_gralloc::{Description, PixelFormat};
use rikka_sync::Mutex;
use rustix::net::{SendAncillaryBuffer, SendFlags};

use crate::allocator::dmabuf;
use crate::completions::{HeldFrames, Told};
use crate::surfaces::{Layer, Surfaces};
use crate::system::State;
use crate::transactions::{Buffer, Transaction};
use crate::vsync::Vsync;
use crate::{System, packages};

pub(crate) const LISTENER: &str = "android.gui.ITransactionComposerListener";
const ON_RELEASE_BUFFER: u32 = 2;
pub(crate) const MOST_ACQUIRED: u32 = 2;

const IS_HIDDEN: u32 = 1;
const IS_OPAQUE: u32 = 2;
const FLIPPED_ACROSS: u32 = 1;
const FLIPPED_DOWN: u32 = 2;
const TURNED: u32 = 4;

#[derive(Debug)]
pub(crate) struct Shown {
    buffer: Arc<Dmabuf>,
    has_alpha: bool,
    replaced: Replaced,
    pending: Mutex<Option<Pending>>,
}

#[derive(Clone, Debug, Default)]
struct Replaced(Arc<AtomicI64>);

impl Shown {
    pub(crate) fn replace_at(&self, time: i64) {
        self.replaced.0.store(time, Ordering::Relaxed);
    }
}

#[derive(Debug)]
struct Pending {
    acquire: Option<OwnedFd>,
    release: Release,
}

#[derive(Debug)]
struct Release {
    identity: u64,
    frame: u64,
    listener: Option<Binder>,
    channel: Option<Arc<OwnedFd>>,
    held: HeldFrames,
    replaced: Replaced,
    vsync: Arc<Vsync>,
}

impl Release {
    fn tell(self) {
        let vsync = Arc::clone(&self.vsync);
        vsync.at(self.replaced.0.load(Ordering::Relaxed), move || {
            self.hand_back()
        });
    }

    fn hand_back(self) {
        if let Some(channel) = &self.channel {
            let mut message = Vec::with_capacity(24);
            message.extend(0_u32.to_le_bytes());
            message.extend(self.identity.to_le_bytes());
            message.extend(self.frame.to_le_bytes());
            message.extend(MOST_ACQUIRED.to_le_bytes());
            let sent = rustix::net::sendmsg(
                channel,
                &[IoSlice::new(&message)],
                &mut SendAncillaryBuffer::default(),
                SendFlags::NOSIGNAL | SendFlags::DONTWAIT,
            );
            if let Err(error) = sent {
                tracing::debug!(%error, "app takes no buffer back");
            }
        }
        if let Some(listener) = &self.listener {
            let mut parcel = Writer::for_interface(LISTENER);
            parcel.i32(1);
            parcel.u64(self.identity);
            parcel.u64(self.frame);
            no_fence(&mut parcel);
            parcel.u32(MOST_ACQUIRED);
            parcel.bool(false);
            if let Err(error) = listener.notify(ON_RELEASE_BUFFER, parcel) {
                tracing::debug!(%error, "app takes no buffer back");
            }
        }
        self.held.release(self.frame);
    }
}

fn no_fence(parcel: &mut Writer) {
    [4, 0, 0].into_iter().for_each(|word| parcel.i32(word));
}

type Token = Option<Binder>;

#[derive(Debug)]
struct Known {
    identity: u64,
    memory: Arc<Dmabuf>,
    has_alpha: bool,
}

#[derive(Debug, Default)]
pub(crate) struct BufferCache(Arc<Mutex<HashMap<Token, HashMap<u64, Known>>>>);

impl BufferCache {
    pub(crate) fn forget(&self, (token, number): &(Token, u64)) {
        if let Some(of_app) = self.0.lock().get_mut(token) {
            of_app.remove(number);
        }
    }

    fn forget_with_app(&self, token: &Token) {
        let Some(Binder::Remote(app)) = token else {
            return;
        };
        let (cache, token) = (Arc::downgrade(&self.0), token.clone());
        let watched = app.when_dead(move || {
            if let Some(cache) = cache.upgrade() {
                cache.lock().remove(&token);
            }
        });
        if let Err(error) = watched {
            tracing::debug!(%error, "app is gone before its buffers are shown");
        }
    }

    pub(crate) fn take(
        &self,
        buffer: Buffer,
        channel: Option<Arc<OwnedFd>>,
        held: &HeldFrames,
        vsync: &Arc<Vsync>,
    ) -> Option<Shown> {
        let (token, number) = &buffer.key;
        let mut cache = self.0.lock();
        if let Some(graphic) = buffer.graphic {
            let description = Description::read(graphic.numbers())?;
            let (identity, format) = (graphic.identity(), graphic.format());
            let memory = graphic.into_memory()?;
            let made = Known {
                identity,
                memory: Arc::new(dmabuf(&description, memory.0)),
                has_alpha: PixelFormat(format).has_alpha(),
            };
            let of_app = cache.entry(token.clone()).or_insert_with(|| {
                self.forget_with_app(token);
                HashMap::new()
            });
            of_app.insert(*number, made);
        }
        let known = cache.get(token)?.get(number)?;
        held.hold(buffer.frame);
        let replaced = Replaced::default();
        Some(Shown {
            replaced: replaced.clone(),
            buffer: Arc::clone(&known.memory),
            has_alpha: known.has_alpha,
            pending: Mutex::new(Some(Pending {
                acquire: buffer.acquire_fence,
                release: Release {
                    identity: known.identity,
                    frame: buffer.frame,
                    listener: buffer.release_listener,
                    channel,
                    held: held.clone(),
                    replaced,
                    vsync: Arc::clone(vsync),
                },
            })),
        })
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        if let Some(pending) = self.pending.lock().take() {
            pending.release.tell();
        }
    }
}

#[derive(Clone, Copy)]
struct Placement {
    x: f32,
    y: f32,
    scale: [f32; 2],
    clip: [f32; 4],
    alpha: f32,
}

impl Placement {
    const WHOLE: Self = Self {
        x: 0.0,
        y: 0.0,
        scale: [1.0; 2],
        clip: [f32::MIN, f32::MIN, f32::MAX, f32::MAX],
        alpha: 1.0,
    };

    fn within(self, layer: &Layer) -> Self {
        let x = self.x + layer.x * self.scale[0];
        let y = self.y + layer.y * self.scale[1];
        let scale = [
            self.scale[0] * layer.scale[0],
            self.scale[1] * layer.scale[1],
        ];
        let clip = match layer.crop {
            Some([left, top, right, bottom]) => {
                let own = [
                    x + left * scale[0],
                    y + top * scale[1],
                    x + right * scale[0],
                    y + bottom * scale[1],
                ];
                [
                    self.clip[0].max(own[0]),
                    self.clip[1].max(own[1]),
                    self.clip[2].min(own[2]),
                    self.clip[3].min(own[3]),
                ]
            }
            None => self.clip,
        };
        Self {
            x,
            y,
            scale,
            clip,
            alpha: self.alpha * layer.alpha,
        }
    }
}

fn turned(transform: u32) -> Transform {
    match transform & (FLIPPED_ACROSS | FLIPPED_DOWN | TURNED) {
        1 => Transform::Flipped,
        2 => Transform::Flipped180,
        3 => Transform::Turned180,
        4 => Transform::Turned270,
        5 => Transform::Flipped270,
        6 => Transform::Flipped90,
        7 => Transform::Turned90,
        _ => Transform::Normal,
    }
}

impl Surfaces {
    pub(crate) fn pieces(&self, task: i32, size: (i32, i32)) -> Vec<Piece> {
        let mut inside: BTreeMap<Option<i32>, Vec<i32>> = BTreeMap::new();
        for (number, layer) in &self.layers {
            let around = layer.relative_to.or(layer.parent);
            if around.is_some() || layer.task == Some(task) {
                inside.entry(around).or_default().push(*number);
            }
        }
        for layers in inside.values_mut() {
            layers.sort_by_key(|number| (self.layers[number].z, *number));
        }
        let mut pieces = Vec::new();
        self.collect(None, size, &inside, &mut pieces);
        pieces
    }

    fn placement(&self, number: i32) -> Option<Placement> {
        let layer = self.layers.get(&number)?;
        let around = match layer.parent {
            Some(parent) => self.placement(parent)?,
            None => Placement::WHOLE,
        };
        (layer.flags & IS_HIDDEN == 0).then(|| around.within(layer))
    }

    fn collect(
        &self,
        around: Option<i32>,
        size: (i32, i32),
        inside: &BTreeMap<Option<i32>, Vec<i32>>,
        pieces: &mut Vec<Piece>,
    ) {
        let Some(layers) = inside.get(&around) else {
            pieces.extend(self.own_piece(around, size));
            return;
        };
        let above = layers.partition_point(|number| self.layers[number].z < 0);
        let visit = |layers: &[i32], pieces: &mut Vec<Piece>| {
            for number in layers {
                let layer = &self.layers[number];
                if layer.flags & IS_HIDDEN != 0 {
                    continue;
                }
                if layer.dim_behind > 0.0 {
                    pieces.push(Piece {
                        layer: -number,
                        contents: Contents::Color([0.0, 0.0, 0.0, 1.0]),
                        source: None,
                        target: [0, 0, size.0, size.1],
                        alpha: layer.dim_behind,
                        transform: Transform::Normal,
                        is_opaque: false,
                    });
                }
                self.collect(Some(*number), size, inside, pieces);
            }
        };
        visit(&layers[..above], pieces);
        pieces.extend(self.own_piece(around, size));
        visit(&layers[above..], pieces);
    }

    fn own_piece(&self, number: Option<i32>, size: (i32, i32)) -> Option<Piece> {
        let number = number?;
        let layer = self.layers.get(&number)?;
        let placement = self.placement(number)?;
        let Placement {
            x, y, scale, clip, ..
        } = placement;
        let (local, contents, source_len, has_alpha) = if let Some(shown) = &layer.buffer {
            let len = [shown.buffer.width as f32, shown.buffer.height as f32];
            let local = match layer.destination {
                Some(place) => place.map(|side| side as f32),
                None => [0.0, 0.0, len[0], len[1]],
            };
            let contents = match shown.pending.lock().take() {
                Some(pending) => {
                    let kept = Arc::clone(shown);
                    Contents::Buffer {
                        buffer: Arc::clone(&shown.buffer),
                        acquire: pending.acquire,
                        released: Released(Box::new(move || {
                            drop(kept);
                            pending.release.tell();
                        })),
                    }
                }
                None => Contents::Unchanged,
            };
            (local, contents, Some(len), shown.has_alpha)
        } else if let (true, Some([red, green, blue])) = (layer.is_effect, layer.color) {
            let color = Contents::Color([red, green, blue, 1.0]);
            ([0.0, 0.0, size.0 as f32, size.1 as f32], color, None, false)
        } else {
            return None;
        };
        let whole = [
            x + local[0] * scale[0],
            y + local[1] * scale[1],
            x + local[2] * scale[0],
            y + local[3] * scale[1],
        ];
        let seen = [
            whole[0].max(clip[0]),
            whole[1].max(clip[1]),
            whole[2].min(clip[2]),
            whole[3].min(clip[3]),
        ];
        let [width, height] = [whole[2] - whole[0], whole[3] - whole[1]];
        let is_seen = seen[2] - seen[0] >= 0.5 && seen[3] - seen[1] >= 0.5;
        if !is_seen || width <= 0.0 || height <= 0.0 {
            if let Contents::Buffer { released, .. } = contents {
                (released.0)();
            }
            return None;
        }
        let source = source_len.filter(|_| seen != whole).map(|[across, down]| {
            let part = |from: f32, start: f32, len: f32, whole: f32| {
                f64::from((from - start) / len * whole)
            };
            [
                part(seen[0], whole[0], width, across),
                part(seen[1], whole[1], height, down),
                f64::from((seen[2] - seen[0]) / width * across),
                f64::from((seen[3] - seen[1]) / height * down),
            ]
        });
        Some(Piece {
            layer: number,
            contents,
            source,
            target: [
                seen[0].round() as i32,
                seen[1].round() as i32,
                (seen[2] - seen[0]).round() as i32,
                (seen[3] - seen[1]).round() as i32,
            ],
            alpha: placement.alpha,
            transform: turned(layer.transform),
            is_opaque: (layer.flags & IS_OPAQUE != 0 || !has_alpha) && placement.alpha >= 1.0,
        })
    }
}

impl System {
    pub(crate) fn transact(&self, transaction: Transaction) {
        let mut told = Told::default();
        told.add(&transaction.listeners, None);
        let ready = {
            let mut state = self.state.lock();
            for key in &transaction.forgotten {
                state.surfaces.cache.forget(key);
            }
            let mut touched = BTreeSet::new();
            for mut change in transaction.changes {
                let listeners = std::mem::take(&mut change.listeners);
                let surface = change.surface.as_ref();
                let Some(layer) = surface.and_then(|surface| state.surfaces.find(surface)) else {
                    told.add(&listeners, None);
                    continue;
                };
                touched.extend(state.surfaces.task_of(layer));
                state.surfaces.apply(layer, change, &self.vsync);
                touched.extend(state.surfaces.task_of(layer));
                told.add(&listeners, state.surfaces.changed(layer).as_ref());
            }
            for task in touched {
                self.present(&mut state, task);
            }
            told.commit(&mut state, &self.vsync)
        };
        ready.tell();
    }

    pub(crate) fn show(&self, state: &mut State) {
        let tasks: Vec<_> = state.tasks.tasks.iter().map(|task| task.number).collect();
        for task in tasks {
            self.present(state, task);
        }
        let gone: Vec<_> = state
            .opened
            .iter()
            .filter(|task| state.tasks.task(**task).is_none())
            .copied()
            .collect();
        for task in gone {
            state.opened.remove(&task);
            self.desktop.close(task);
        }
    }

    fn present(&self, state: &mut State, number: i32) {
        let Some(task) = state.tasks.task(number) else {
            return;
        };
        let (size, keeps_size) = ((task.width, task.height), task.keeps_size);
        let pieces = state.surfaces.pieces(number, size);
        tracing::trace!(task = number, ?pieces, "shows layers");
        if !state.opened.contains(&number) {
            if pieces.is_empty() {
                return;
            }
            let (title, app) = self.names_of(state, number);
            let kept = keeps_size.then_some(size);
            let size = kept.map_or(size, |kept| self.device.lock().first_size_of(kept));
            self.desktop.open(number, &title, &app, size, kept);
            state.opened.insert(number);
        }
        self.desktop.show(number, pieces);
    }

    pub(crate) fn names_of(&self, state: &State, task: i32) -> (String, String) {
        let package = state
            .tasks
            .task(task)
            .and_then(|task| Some(task.activities.first()?.package().to_owned()))
            .unwrap_or_else(|| packages::ANDROID.to_owned());
        let device = self.device.lock().clone();
        let packages = self.packages.lock();
        let label = packages.get(&package).and_then(|app| app.label(&device));
        (label.unwrap_or_else(|| package.clone()), package)
    }
}
