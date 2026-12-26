use std::collections::BTreeMap;
use std::sync::Arc;

use rikka_nt_com::{HResult, Held, Made, Outcome, Scratch};
use rikka_nt_kernel::subsystem::{User, Width, current_thread_id};
use rikka_nt_shared::Mutex;
use rikka_nt_win32k::{
    EFFECT_COPY, FILES, Offered, Point, Position, Taker, Target, answer_drag, drop_files,
    finish_drag, inside_of,
};

use crate::data::Data;
use crate::{memory, source};

const DRAG_ENTER: usize = 3;
const DRAG_OVER: usize = 4;
const DRAG_LEAVE: usize = 5;
const DROP: usize = 6;

#[derive(Debug)]
enum Contents {
    Own(Held),
    Foreign(Made),
}

impl Contents {
    fn address(&self) -> u64 {
        match self {
            Self::Own(object) => object.address(),
            Self::Foreign(object) => object.interface(0),
        }
    }
}

#[derive(Debug)]
struct Over {
    target: Target,
    object: Option<Held>,
    contents: Contents,
    offered: Arc<Offered>,
    effects: u32,
}

static OVER: Mutex<BTreeMap<u32, Arc<Over>>> = Mutex::new(BTreeMap::new());

fn here() -> Option<Arc<Over>> {
    OVER.lock().get(&current_thread_id()).cloned()
}

fn take() -> Option<Arc<Over>> {
    OVER.lock().remove(&current_thread_id())
}

fn point(at: Point) -> Vec<u64> {
    let (x, y) = (u64::from(at.x as u32), u64::from(at.y as u32));
    match Width::of_process() {
        Width::Narrow => vec![x, y],
        Width::Wide => vec![x | y << 32],
    }
}

impl Over {
    fn ask(&self, object: &Held, method: usize, position: Position) -> Outcome<u32> {
        let scratch = Scratch::new()?;
        let effect = scratch.put(&self.effects.to_le_bytes())?;
        let mut arguments = Vec::new();
        if method != DRAG_OVER {
            arguments.push(self.contents.address());
        }
        arguments.push(position.keys.into());
        arguments.extend(point(position.at));
        arguments.push(effect);
        object.call(method, &arguments)?;
        let effect: u32 = User::new(effect).read()?;
        Ok(effect & self.effects)
    }

    fn consider(&self, method: usize, position: Position) -> u32 {
        match &self.object {
            Some(object) => self.ask(object, method, position).unwrap_or_else(|error| {
                tracing::debug!(?error, "target refused");
                0
            }),
            None if self.offered.formats().any(|format| format == FILES) => EFFECT_COPY,
            None => 0,
        }
    }

    fn drop_files(&self, position: Position) -> Outcome<u32> {
        const POINT_AT: usize = 4;
        let mut bytes = self.offered.read(FILES).ok_or(HResult::FAILED)?;
        let at = inside_of(self.target.window, position.at);
        let places = bytes
            .get_mut(POINT_AT..POINT_AT + 8)
            .ok_or(HResult::FAILED)?;
        places[..4].copy_from_slice(&at.x.to_le_bytes());
        places[4..].copy_from_slice(&at.y.to_le_bytes());
        drop_files(self.target.window, memory::allocate(&bytes)?);
        Ok(EFFECT_COPY)
    }
}

pub(crate) fn enter(target: Target, offered: Arc<Offered>, position: Position) {
    let made = || {
        let object = match target.taker {
            Taker::Object(address) => Some(Held::new(address)?),
            Taker::Window => None,
        };
        let (contents, effects) = match source::own() {
            Some((data, effects)) => (Contents::Own(data), effects),
            None => (
                Contents::Foreign(Data::of(offered.clone())?),
                offered.effects,
            ),
        };
        Ok(Over {
            target,
            object,
            contents,
            offered,
            effects,
        })
    };
    let over: Outcome<Over> = made();
    match over {
        Ok(over) => {
            let over = Arc::new(over);
            let before = OVER.lock().insert(current_thread_id(), over.clone());
            drop(before);
            answer_drag(over.consider(DRAG_ENTER, position));
        }
        Err(error) => {
            tracing::warn!(?error, "failed to show target what comes");
            answer_drag(0);
        }
    }
}

pub(crate) fn move_to(position: Position) {
    if let Some(over) = here() {
        answer_drag(over.consider(DRAG_OVER, position));
    }
}

pub(crate) fn leave() {
    if let Some(over) = take()
        && let Some(object) = &over.object
        && let Err(error) = object.call(DRAG_LEAVE, &[])
    {
        tracing::debug!(?error, "target did not hear that something left");
    }
}

pub(crate) fn drop_at(position: Position) {
    let Some(over) = take() else {
        finish_drag(0);
        return;
    };
    let effect = match &over.object {
        Some(object) => over.ask(object, DROP, position),
        None => over.drop_files(position),
    };
    let effect = effect.unwrap_or_else(|error| {
        tracing::debug!(?error, "target took nothing");
        0
    });
    if matches!(over.contents, Contents::Own(_)) {
        source::note_taken(effect);
    }
    finish_drag(effect);
}
