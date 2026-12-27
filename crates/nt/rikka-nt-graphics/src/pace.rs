use std::time::{Duration, Instant};

use rikka_sync::Mutex;

const PERIOD: Duration = Duration::from_secs(5);
const LONG_FRAME: Duration = Duration::from_millis(30);

struct Period {
    begun: Instant,
    frames: u32,
    long_frames: u32,
    longest: Duration,
    presenting: Duration,
}

impl Period {
    fn new(begun: Instant) -> Self {
        Self {
            begun,
            frames: 0,
            long_frames: 0,
            longest: Duration::ZERO,
            presenting: Duration::ZERO,
        }
    }
}

struct Pace {
    presented: Instant,
    period: Period,
}

pub(crate) fn measured<T>(present: impl FnOnce() -> T) -> T {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return present();
    }
    let begun = Instant::now();
    let answer = present();
    note(begun, Instant::now());
    answer
}

fn note(begun: Instant, presented: Instant) {
    static PACE: Mutex<Option<Pace>> = Mutex::new(None);
    let mut pace = PACE.lock();
    let Some(pace) = &mut *pace else {
        *pace = Some(Pace {
            presented,
            period: Period::new(presented),
        });
        return;
    };
    let frame = presented - std::mem::replace(&mut pace.presented, presented);
    let presenting = presented - begun;
    if frame >= LONG_FRAME {
        tracing::debug!(?frame, ?presenting, "long frame");
    }
    let period = &mut pace.period;
    period.frames += 1;
    period.long_frames += u32::from(frame >= LONG_FRAME);
    period.longest = period.longest.max(frame);
    period.presenting += presenting;
    let lasted = presented - period.begun;
    if lasted >= PERIOD {
        tracing::debug!(
            frames_per_second = (f64::from(period.frames) / lasted.as_secs_f64()).round(),
            long_frames = period.long_frames,
            longest = ?period.longest,
            presenting = ?(period.presenting / period.frames),
            "pace"
        );
        *period = Period::new(presented);
    }
}
