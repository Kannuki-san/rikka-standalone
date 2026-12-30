use std::fmt;
use std::time::{Duration, Instant};

const WARM_UP: Duration = Duration::from_secs(2);

pub(crate) struct Pace {
    begun: Instant,
    lasting: Duration,
    last: Instant,
    recording: Duration,
    frames: Vec<Duration>,
}

impl Pace {
    pub(crate) fn new(lasting: Duration) -> Self {
        let now = Instant::now();
        Self {
            begun: now,
            lasting,
            last: now,
            recording: Duration::ZERO,
            frames: Vec::new(),
        }
    }

    pub(crate) fn is_over(&self) -> bool {
        self.begun.elapsed() >= WARM_UP + self.lasting
    }

    pub(crate) fn recorded(&mut self) {
        if self.begun.elapsed() >= WARM_UP {
            self.recording += self.last.elapsed();
        }
    }

    pub(crate) fn presented(&mut self) {
        let now = Instant::now();
        let frame = now - std::mem::replace(&mut self.last, now);
        if now - self.begun >= WARM_UP {
            self.frames.push(frame);
        }
    }
}

impl fmt::Display for Pace {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut sorted = self.frames.clone();
        sorted.sort_unstable();
        let Some(longest) = sorted.last() else {
            return formatter.write_str("no frames");
        };
        let count = sorted.len();
        let whole: Duration = sorted.iter().sum();
        let milliseconds = |duration: Duration| duration.as_secs_f64() * 1000.0;
        write!(
            formatter,
            "{:.1} fps, mean {:.3} ms, p99 {:.3} ms, longest {:.3} ms, recording {:.3} ms",
            count as f64 / whole.as_secs_f64(),
            milliseconds(whole) / count as f64,
            milliseconds(sorted[count * 99 / 100]),
            milliseconds(*longest),
            milliseconds(self.recording) / count as f64,
        )
    }
}
