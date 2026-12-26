const TICKS_IN_SECOND: f64 = 1e7;

/// What a controller tells its animations.
#[derive(Clone, Copy, Debug)]
pub struct Orders {
    /// Where to go on from, from 0 to 1.
    pub progress: Option<f32>,
    /// How much faster than usual, below zero for backwards.
    pub rate: f32,
}

impl Orders {
    /// Those for an animation nobody controls.
    pub const NONE: Self = Self {
        progress: None,
        rate: 1.0,
    };

    pub fn is_backward(self) -> bool {
        self.rate < 0.0
    }
}

/// How far an animation is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Playhead {
    place: f64,
    at: Option<i64>,
    sought: Option<f32>,
}

impl Playhead {
    /// Goes on to a time and tells the seconds from the begin, which is when
    /// it first does. `place_of` tells where a progress is.
    pub fn advance(
        &mut self,
        now: i64,
        is_playing: bool,
        orders: Orders,
        place_of: impl Fn(f32) -> f32,
    ) -> f32 {
        let since = self.at.replace(now).map_or(0, |at| now - at);
        if is_playing {
            self.place += since as f64 / TICKS_IN_SECOND * f64::from(orders.rate);
            self.place = self.place.max(0.0);
        }
        if orders.progress != self.sought {
            self.sought = orders.progress;
            if let Some(progress) = orders.progress {
                self.place = place_of(progress).into();
            }
        }
        self.place as f32
    }
}
