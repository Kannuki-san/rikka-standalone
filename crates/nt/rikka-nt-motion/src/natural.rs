/// What pulls a value to its goal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Force {
    Spring {
        /// 1 for one that arrives without swinging.
        damping: f32,
        /// How long a swing takes, in seconds.
        period: f32,
    },
    Gravity {
        acceleration: f32,
        /// How much of the speed is left after touching the goal.
        restitution: f32,
    },
}

const NEARLY: f32 = 1e-3;

impl Force {
    /// How far from its goal a value is so many seconds after it was at a
    /// distance with a speed, and whether it stays there.
    pub fn distance(self, distance: f32, speed: f32, time: f32) -> (f32, bool) {
        match self {
            Self::Spring { damping, period } => spring(damping, period, distance, speed, time),
            Self::Gravity {
                acceleration,
                restitution,
            } => gravity(acceleration, restitution, distance, speed, time),
        }
    }
}

fn spring(damping: f32, period: f32, distance: f32, speed: f32, time: f32) -> (f32, bool) {
    const LEAST_PERIOD: f32 = 1e-4;
    const NEARLY_CRITICAL: f32 = 1e-4;
    let frequency = std::f32::consts::TAU / period.max(LEAST_PERIOD);
    let damping = damping.max(0.0);
    let fall = damping * frequency;
    let (left, most) = if (damping - 1.0).abs() < NEARLY_CRITICAL {
        let drift = speed + frequency * distance;
        let shrunk = (-frequency * time).exp();
        (
            (distance + drift * time) * shrunk,
            (distance.abs() + drift.abs() * time) * shrunk,
        )
    } else if damping < 1.0 {
        let swing = frequency * (1.0 - damping * damping).sqrt();
        let lead = (speed + fall * distance) / swing;
        let (sin, cos) = (swing * time).sin_cos();
        let shrunk = (-fall * time).exp();
        (
            (distance * cos + lead * sin) * shrunk,
            distance.hypot(lead) * shrunk,
        )
    } else {
        let spread = frequency * (damping * damping - 1.0).sqrt();
        let (slow, fast) = (spread - fall, -spread - fall);
        let slow_part = (speed - fast * distance) / (slow - fast);
        let fast_part = distance - slow_part;
        let (slow_left, fast_left) = (
            slow_part * (slow * time).exp(),
            fast_part * (fast * time).exp(),
        );
        (slow_left + fast_left, slow_left.abs() + fast_left.abs())
    };
    (
        left,
        most <= NEARLY * distance.abs().max(1.0) && damping > 0.0,
    )
}

fn gravity(
    acceleration: f32,
    restitution: f32,
    distance: f32,
    speed: f32,
    time: f32,
) -> (f32, bool) {
    const MOST_TOUCHES: u32 = 64;
    let side = if distance < 0.0 { -1.0 } else { 1.0 };
    let (mut height, mut speed, mut left) = (distance * side, speed * side, time);
    let pull = acceleration.abs();
    if pull == 0.0 {
        return (distance, true);
    }
    for _ in 0..MOST_TOUCHES {
        let touch = (speed + (speed * speed + 2.0 * pull * height).sqrt()) / pull;
        if left < touch {
            let height = height + speed * left - pull * left * left / 2.0;
            return (height * side, false);
        }
        left -= touch;
        speed = (pull * touch - speed) * restitution.clamp(0.0, 1.0);
        height = 0.0;
        if speed * speed / (2.0 * pull) < NEARLY {
            break;
        }
    }
    (0.0, true)
}
