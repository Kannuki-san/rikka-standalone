use animator_track::{Keyframe, Tracks};
use rikka_keyframe::Framed;
use rikka_model_core::FastenerKind;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Closed {
    pub from: f32,
    pub to: f32,
}

impl Closed {
    pub const WHOLE: Closed = Closed { from: 0.0, to: 1.0 };
    pub const OPEN: Closed = Closed { from: 0.0, to: 0.0 };

    #[must_use]
    pub fn new(from: f32, to: f32) -> Closed {
        let share = |value: f32| match value.is_finite() {
            true => value.clamp(0.0, 1.0),
            false => 0.0,
        };
        let (from, to) = (share(from), share(to));
        match from < to {
            true => Closed { from, to },
            false => Closed { from, to: from },
        }
    }

    #[must_use]
    pub fn is_open(self) -> bool {
        self.from >= self.to
    }

    #[must_use]
    pub fn is_whole(self) -> bool {
        self == Closed::WHOLE
    }

    #[must_use]
    pub fn toggled(self) -> Closed {
        match self.is_open() {
            true => Closed::WHOLE,
            false => Closed::OPEN,
        }
    }

    #[must_use]
    pub fn beginning_at(self, from: f32) -> Closed {
        Closed::new(from.min(self.to), self.to)
    }

    #[must_use]
    pub fn ending_at(self, to: f32) -> Closed {
        Closed::new(self.from, to.max(self.from))
    }

    fn toward(self, other: Closed, share: f32) -> Closed {
        let blend = |one: f32, other: f32| one + (other - one) * share;
        Closed::new(blend(self.from, other.from), blend(self.to, other.to))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FastenerKey {
    pub fastener: String,
    pub frame: u32,
    pub closed: Closed,
}

impl Framed for FastenerKey {
    type Frame = u32;

    fn frame(&self) -> u32 {
        self.frame
    }
}

impl Keyframe for FastenerKey {
    type Id = String;

    fn id(&self) -> &String {
        &self.fastener
    }

    fn at_frame(self, frame: u32) -> Self {
        Self { frame, ..self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Travel {
    Slides,
    Snaps,
}

impl Travel {
    #[must_use]
    pub fn of(kind: FastenerKind) -> Travel {
        match kind {
            FastenerKind::Zipper(_) | FastenerKind::Lacing => Travel::Slides,
            FastenerKind::Button
            | FastenerKind::Snap
            | FastenerKind::Hook
            | FastenerKind::Tape
            | FastenerKind::Buckle
            | FastenerKind::Tie => Travel::Snaps,
        }
    }
}

pub(crate) fn closed_at(
    keys: &Tracks<FastenerKey>,
    fastener: &str,
    frame: f32,
    travel: Travel,
) -> Closed {
    let keys = keys.keys(fastener);
    let next = keys.partition_point(|key| key.frame as f32 <= frame);
    let Some(before) = next.checked_sub(1).map(|at| &keys[at]) else {
        return Closed::WHOLE;
    };
    match (travel, keys.get(next)) {
        (Travel::Slides, Some(after)) => {
            let span = (after.frame - before.frame) as f32;
            let share = (frame - before.frame as f32) / span;
            before.closed.toward(after.closed, share)
        }
        _ => before.closed,
    }
}
