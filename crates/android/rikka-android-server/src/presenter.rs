use std::collections::{BTreeMap, HashMap};
use std::io::IoSlice;
use std::os::fd::{AsFd as _, OwnedFd};
use std::sync::Arc;

use rikka_android_binder::{Binder, Writer};
use rikka_android_desktop::{Contents, Dmabuf, Piece, Released, Transform};
use rikka_android_gralloc::{Description, PixelFormat};
use rikka_sync::Mutex;
use rustix::net::{SendAncillaryBuffer, SendFlags};

use crate::allocator::dmabuf;
use crate::surfaces::{Layer, Surfaces};
use crate::system::State;
use crate::transactions::{Buffer, Change, Listener, Transaction};
use crate::vsync::now;
use crate::{System, packages};

const LISTENER: &str = "android.gui.ITransactionComposerListener";
const ON_TRANSACTION_COMPLETED: u32 = 1;
const ON_RELEASE_BUFFER: u32 = 2;
/// How many buffers of an app may wait for the screen.
pub(crate) const MOST_ACQUIRED: u32 = 2;

const IS_HIDDEN: u32 = 1;
const IS_OPAQUE: u32 = 2;
const FLIPPED_ACROSS: u32 = 1;
const FLIPPED_DOWN: u32 = 2;
const TURNED: u32 = 4;

/// A buffer that is on its way to the screen or there already.
#[derive(Debug)]
pub(crate) struct Shown {
    buffer: Arc<Dmabuf>,
    has_alpha: bool,
    /// What is still to be told about it, until the desktop has it.
    pending: Mutex<Option<Pending>>,
}

#[derive(Debug)]
struct Pending {
    acquire: Option<OwnedFd>,
    release: Release,
}

/// Tells an app that a buffer is free again.
#[derive(Debug)]
struct Release {
    identity: u64,
    frame: u64,
    listener: Option<Binder>,
    channel: Option<Arc<OwnedFd>>,
}

impl Release {
    fn tell(self) {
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
    }
}

fn no_fence(parcel: &mut Writer) {
    [4, 0, 0].into_iter().for_each(|word| parcel.i32(word));
}

/// Buffers apps send once and then only name.
#[derive(Debug, Default)]
pub(crate) struct BufferCache {
    known: HashMap<(Option<Binder>, u64), (u64, Arc<Dmabuf>, bool)>,
}

impl BufferCache {
    pub(crate) fn forget(&mut self, key: &(Option<Binder>, u64)) {
        self.known.remove(key);
    }

    /// The buffer an app means, ready to be shown.
    pub(crate) fn take(&mut self, buffer: Buffer, channel: Option<Arc<OwnedFd>>) -> Option<Shown> {
        if let Some(graphic) = buffer.graphic {
            let description = Description::read(&graphic.numbers)?;
            let memory = graphic.files.into_iter().next()?;
            let has_alpha = PixelFormat(graphic.format).has_alpha();
            let made = (graphic.identity, Arc::new(dmabuf(&description, memory)), has_alpha);
            self.known.insert(buffer.key.clone(), made);
        }
        let (identity, memory, has_alpha) = self.known.get(&buffer.key)?;
        Some(Shown {
            buffer: Arc::clone(memory),
            has_alpha: *has_alpha,
            pending: Mutex::new(Some(Pending {
                acquire: buffer.acquire_fence,
                release: Release {
                    identity: *identity,
                    frame: buffer.frame,
                    listener: buffer.release_listener,
                    channel,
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

/// Where a layer lies in its window, from all the layers around it.
#[derive(Clone, Copy)]
struct Placement {
    x: f32,
    y: f32,
    scale: [f32; 2],
    /// Left, top, right and bottom.
    clip: [f32; 4],
    alpha: f32,
}

impl Placement {
    fn within(self, layer: &Layer) -> Self {
        let x = self.x + layer.x * self.scale[0];
        let y = self.y + layer.y * self.scale[1];
        let scale = [self.scale[0] * layer.scale[0], self.scale[1] * layer.scale[1]];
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
    /// The visible layers of a task, from the bottom to the top.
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
        let whole = Placement {
            x: 0.0,
            y: 0.0,
            scale: [1.0; 2],
            clip: [f32::MIN, f32::MIN, f32::MAX, f32::MAX],
            alpha: 1.0,
        };
        let mut pieces = Vec::new();
        self.collect(None, whole, size, &inside, &mut pieces);
        pieces
    }

    fn collect(
        &self,
        around: Option<i32>,
        placement: Placement,
        size: (i32, i32),
        inside: &BTreeMap<Option<i32>, Vec<i32>>,
        pieces: &mut Vec<Piece>,
    ) {
        let Some(layers) = inside.get(&around) else {
            pieces.extend(self.own_piece(around, placement, size));
            return;
        };
        let above = layers.partition_point(|number| self.layers[number].z < 0);
        let mut visit = |layers: &[i32], pieces: &mut Vec<Piece>| {
            for number in layers {
                let layer = &self.layers[number];
                if layer.flags & IS_HIDDEN == 0 {
                    let placement = placement.within(layer);
                    self.collect(Some(*number), placement, size, inside, pieces);
                }
            }
        };
        visit(&layers[..above], pieces);
        pieces.extend(self.own_piece(around, placement, size));
        visit(&layers[above..], pieces);
    }

    fn own_piece(
        &self,
        number: Option<i32>,
        placement: Placement,
        size: (i32, i32),
    ) -> Option<Piece> {
        let number = number?;
        let layer = self.layers.get(&number)?;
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

/// Who hears that changes were made, with the layers they hear about.
#[derive(Default)]
struct Told(Vec<(Binder, Vec<(i64, i32)>, Vec<Binder>)>);

impl Told {
    fn add(&mut self, listeners: &[Listener], surface: Option<&Binder>) {
        for Listener {
            listener,
            callbacks,
        } in listeners
        {
            let Some(listener) = listener else {
                continue;
            };
            let at = match self.0.iter().position(|(known, ..)| known == listener) {
                Some(at) => at,
                None => {
                    self.0.push((listener.clone(), Vec::new(), Vec::new()));
                    self.0.len() - 1
                }
            };
            let (_, known, surfaces) = &mut self.0[at];
            for callback in callbacks {
                if !known.contains(callback) {
                    known.push(*callback);
                }
            }
            surfaces.extend(surface.cloned());
        }
    }

    fn tell(self) {
        let time = now();
        for (listener, callbacks, surfaces) in self.0 {
            let mut parcel = Writer::for_interface(LISTENER);
            parcel.i32(1);
            parcel.i32(1);
            parcel.i32(1);
            parcel.list(callbacks, |parcel, (identity, kind)| {
                parcel.i32(1);
                parcel.i64(identity);
                parcel.i32(kind);
            });
            parcel.i64(time);
            parcel.bool(false);
            parcel.list(&surfaces, |parcel, surface| {
                parcel.i32(1);
                surface_stats(parcel, surface, time);
            });
            if let Err(error) = listener.notify(ON_TRANSACTION_COMPLETED, parcel) {
                tracing::debug!(%error, "app hears no more of its layers");
            }
        }
    }
}

fn surface_stats(parcel: &mut Writer, surface: &Binder, time: i64) {
    parcel.binder(Some(surface));
    parcel.bool(false);
    parcel.i64(time);
    parcel.bool(false);
    parcel.bool(true);
    parcel.u32(0);
    parcel.u32(MOST_ACQUIRED);
    parcel.bool(false);
    parcel.i32(1);
    parcel.u64(0);
    parcel.u64(0);
    parcel.bool(false);
    (0..5).for_each(|_| parcel.i64(0));
    parcel.i32(1);
    parcel.u64(0);
    parcel.u64(0);
}

impl System {
    /// Changes layers as an app asks, and shows them.
    pub(crate) fn transact(&self, transaction: Transaction) {
        let mut told = Told::default();
        told.add(&transaction.listeners, None);
        {
            let mut state = self.state.lock();
            for key in &transaction.forgotten {
                state.surfaces.cache.forget(key);
            }
            for change in transaction.changes {
                let Change {
                    listeners, surface, ..
                } = &change;
                told.add(listeners, surface.as_ref());
                state.surfaces.apply(change);
            }
            self.show(&mut state);
        }
        told.tell();
    }

    /// Brings what all layers show to the desktop.
    pub(crate) fn show(&self, state: &mut State) {
        let tasks: Vec<_> = state
            .tasks
            .tasks
            .iter()
            .map(|task| (task.number, (task.width, task.height)))
            .collect();
        for (task, size) in tasks {
            let pieces = state.surfaces.pieces(task, size);
            tracing::trace!(task, ?pieces, "shows layers");
            if !state.opened.contains(&task) {
                if pieces.is_empty() {
                    continue;
                }
                let (title, app) = self.names_of(state, task);
                self.desktop.open(task, &title, &app, size);
                state.opened.insert(task);
            }
            self.desktop.show(task, pieces);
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

    /// The title of a task's window, and the name its app goes by.
    fn names_of(&self, state: &State, task: i32) -> (String, String) {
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
