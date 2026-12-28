use crate::Force;

const TICKS_IN_SECOND: f64 = 1e7;

/// What speeds count for a value, by seconds.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// Below it a value stands still.
    pub least: f32,
    pub most: f32,
}

const PULL: Force = Force::Spring {
    damping: 0.9,
    period: std::f32::consts::TAU / 15.0,
};

#[derive(Clone, Copy, Debug)]
struct Pulled {
    to: f32,
    distance: f32,
    speed: f32,
    begun: i64,
}

impl Pulled {
    fn at(&self, now: i64) -> (f32, bool) {
        let time = seconds(self.begun, now);
        let (distance, is_still) = PULL.distance(self.distance, self.speed, time);
        (self.to + distance, is_still)
    }
}

/// One value that slows down.
#[derive(Clone, Debug)]
pub struct Glide {
    start: f32,
    speed: f32,
    kept: f32,
    begun: i64,
    len: f32,
    stretch: f32,
    pulled: Option<Pulled>,
    last: (i64, f32),
}

fn seconds(begun: i64, now: i64) -> f32 {
    ((now - begun) as f64 / TICKS_IN_SECOND) as f32
}

impl Glide {
    /// Nothing for a value that is too slow to move.
    pub fn new(start: f32, speed: f32, kept: f32, pace: Pace, now: i64) -> Option<Self> {
        const LEAST_KEPT: f32 = 1e-6;
        let speed = speed.clamp(-pace.most, pace.most);
        if speed.abs() <= pace.least || kept < LEAST_KEPT {
            return None;
        }
        let kept = kept.min(1.0);
        let len = if kept < 1.0 {
            (pace.least / speed.abs()).ln() / kept.ln()
        } else {
            f32::INFINITY
        };
        Some(Self {
            start,
            speed,
            kept,
            begun: now,
            len,
            stretch: 1.0,
            pulled: None,
            last: (now, start),
        })
    }

    fn way(&self, time: f32) -> f32 {
        let time = time.min(self.len);
        let way = if self.kept < 1.0 {
            self.speed * (self.kept.powf(time) - 1.0) / self.kept.ln()
        } else if time.is_finite() {
            self.speed * time
        } else {
            f32::MAX.copysign(self.speed)
        };
        way * self.stretch
    }

    /// Where it comes to rest by itself.
    pub fn end(&self) -> f32 {
        self.start + self.way(self.len)
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// The speed at a time after it began.
    pub fn speed_at(&self, now: i64) -> f32 {
        let time = seconds(self.begun, now);
        self.speed * self.stretch * self.kept.powf(time.min(self.len))
    }

    /// Lets it come to rest somewhere else.
    pub fn end_at(&mut self, end: f32) {
        const LEAST_WAY: f32 = 1.0;
        let way = self.end() - self.start;
        if way.abs() >= LEAST_WAY && way.is_finite() {
            self.stretch = (end - self.start) / way;
        } else {
            self.pulled = Some(Pulled {
                to: end,
                distance: self.start - end,
                speed: 0.0,
                begun: self.begun,
            });
        }
    }

    /// Goes on as before from another place.
    pub fn shift(&mut self, way: f32) {
        self.start += way;
        self.last.1 += way;
        if let Some(pulled) = &mut self.pulled {
            pulled.to += way;
        }
    }

    /// The value at a time, and whether it stays that. It comes back to the
    /// ends it went over.
    pub fn at(&mut self, now: i64, [low, high]: [f32; 2]) -> (f32, bool) {
        if let Some(pulled) = &self.pulled {
            return pulled.at(now);
        }
        let time = seconds(self.begun, now);
        let value = self.start + self.way(time);
        let bound = value.clamp(low, high.max(low));
        if bound != value && (value - bound) * (value - self.last.1) >= 0.0 {
            let pulled = Pulled {
                to: bound,
                distance: 0.0,
                speed: self.speed_at(now),
                begun: self.last.0.max(now - (TICKS_IN_SECOND / 60.0) as i64),
            };
            self.pulled = Some(pulled);
            return pulled.at(now);
        }
        self.last = (now, value);
        (value, time >= self.len)
    }
}
