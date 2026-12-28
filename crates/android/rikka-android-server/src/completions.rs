use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use rikka_android_binder::{Binder, Writer};
use rikka_sync::Mutex;

use crate::System;
use crate::presenter::{LISTENER, MOST_ACQUIRED};
use crate::system::State;
use crate::transactions::Listener;
use crate::vsync::{Vsync, now};

const ON_TRANSACTION_COMPLETED: u32 = 1;
const ON_COMPLETE: i32 = 0;
const PRESENT: i32 = 1;

/// The frames of a layer whose buffers the desktop still has.
#[derive(Clone, Debug, Default)]
pub(crate) struct HeldFrames(Arc<Mutex<BTreeSet<u64>>>);

impl HeldFrames {
    pub(crate) fn hold(&self, frame: u64) {
        self.0.lock().insert(frame);
    }

    pub(crate) fn release(&self, frame: u64) {
        self.0.lock().remove(&frame);
    }

    fn has_before(&self, frame: u64) -> bool {
        self.0.lock().first().is_some_and(|first| *first < frame)
    }
}

/// A layer a transaction changed, with the frame it showed then and the one
/// before.
#[derive(Clone, Debug)]
pub(crate) struct Changed {
    pub(crate) surface: Binder,
    pub(crate) frame: u64,
    pub(crate) previous_frame: u64,
    pub(crate) held: HeldFrames,
}

/// Something to tell an app about its transactions.
#[derive(Debug)]
struct Completion {
    listener: Binder,
    callbacks: Vec<(i64, i32)>,
    layers: Vec<Changed>,
    /// The frame it shows in, before which apps may not hear of it.
    due: i64,
}

impl Completion {
    /// Apps take buffers of older frames back when they hear of a newer one,
    /// so they may not hear of it before those are free.
    fn is_ready(&self, time: i64) -> bool {
        self.due <= time
            && !self
                .layers
                .iter()
                .any(|layer| layer.held.has_before(layer.frame))
    }

    fn tell(self) {
        let time = now();
        let mut parcel = Writer::for_interface(LISTENER);
        parcel.i32(PRESENT);
        parcel.i32(1);
        parcel.i32(PRESENT);
        parcel.list(self.callbacks, |parcel, (identity, kind)| {
            parcel.i32(PRESENT);
            parcel.i64(identity);
            parcel.i32(kind);
        });
        parcel.i64(time);
        parcel.bool(false);
        parcel.list(&self.layers, |parcel, layer| {
            parcel.i32(PRESENT);
            layer.write(parcel, time);
        });
        if let Err(error) = self.listener.notify(ON_TRANSACTION_COMPLETED, parcel) {
            tracing::debug!(%error, "app hears no more of its layers");
        }
    }
}

impl Changed {
    fn write(&self, parcel: &mut Writer, time: i64) {
        parcel.binder(Some(&self.surface));
        parcel.bool(false);
        parcel.i64(time);
        parcel.bool(false);
        parcel.bool(true);
        parcel.u32(0);
        parcel.u32(MOST_ACQUIRED);
        parcel.bool(false);
        parcel.i32(PRESENT);
        parcel.u64(self.frame);
        parcel.u64(self.previous_frame);
        parcel.bool(false);
        (0..5).for_each(|_| parcel.i64(0));
        parcel.i32(PRESENT);
        parcel.u64(0);
        parcel.u64(0);
    }
}

/// What one transaction has to tell, before it is known when.
#[derive(Debug, Default)]
pub(crate) struct Told {
    committed: Vec<Completion>,
    completed: Vec<Completion>,
}

impl Told {
    pub(crate) fn add(&mut self, listeners: &[Listener], layer: Option<&Changed>) {
        for known in listeners {
            let Some(listener) = &known.listener else {
                continue;
            };
            let (completed, committed): (Vec<_>, Vec<_>) = known
                .callbacks
                .iter()
                .copied()
                .partition(|(_, kind)| *kind == ON_COMPLETE);
            for (list, callbacks) in [
                (&mut self.completed, completed),
                (&mut self.committed, committed),
            ] {
                if callbacks.is_empty() {
                    continue;
                }
                let at = match list.iter().position(|other| other.listener == *listener) {
                    Some(at) => at,
                    None => {
                        list.push(Completion {
                            listener: listener.clone(),
                            callbacks: Vec::new(),
                            layers: Vec::new(),
                            due: 0,
                        });
                        list.len() - 1
                    }
                };
                let completion = &mut list[at];
                for callback in callbacks {
                    if !completion.callbacks.contains(&callback) {
                        completion.callbacks.push(callback);
                    }
                }
                completion.layers.extend(layer.cloned());
            }
        }
    }

    /// Tells what was taken over, and leaves the rest until it has shown.
    pub(crate) fn commit(self, state: &mut State, vsync: &Vsync) -> Ready {
        if !self.completed.is_empty() {
            let due = vsync.ask_for_frame();
            let completed = self.completed.into_iter();
            state
                .completions
                .0
                .extend(completed.map(|completion| Completion { due, ..completion }));
        }
        let mut ready = state.completions.take_ready();
        ready.0.splice(0..0, self.committed);
        ready
    }
}

/// What waits for buffers to come back, in the order it happened.
#[derive(Debug, Default)]
pub(crate) struct Completions(VecDeque<Completion>);

impl Completions {
    fn waits_for_frame(&self) -> bool {
        let time = now();
        self.0.iter().any(|completion| completion.due > time)
    }

    fn take_ready(&mut self) -> Ready {
        let time = now();
        let (mut ready, mut waiting) = (Vec::new(), VecDeque::new());
        for completion in self.0.drain(..) {
            let is_behind = waiting
                .iter()
                .any(|other: &Completion| other.listener == completion.listener);
            match !is_behind && completion.is_ready(time) {
                true => ready.push(completion),
                false => waiting.push_back(completion),
            }
        }
        self.0 = waiting;
        Ready(ready)
    }
}

/// What apps can be told now, once nothing of the services is locked.
#[derive(Debug)]
#[must_use]
pub(crate) struct Ready(Vec<Completion>);

impl Ready {
    pub(crate) fn tell(self) {
        self.0.into_iter().for_each(Completion::tell);
    }
}

impl System {
    /// Tells apps what waited for a frame, or for buffers that the desktop gave
    /// back.
    pub(crate) fn tell_completions(&self) {
        let ready = {
            let mut state = self.state.lock();
            let ready = state.completions.take_ready();
            if state.completions.waits_for_frame() {
                self.vsync.ask_for_frame();
            }
            ready
        };
        ready.tell();
    }
}
