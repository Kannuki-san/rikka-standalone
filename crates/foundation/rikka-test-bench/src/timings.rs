use std::time::Duration;

/// How long the runs of one case took.
#[derive(Clone, Debug, Default)]
pub struct Timings {
    sorted: Vec<Duration>,
}

impl Timings {
    /// The time at `share` of the way from the fastest run (0) to the slowest (1).
    ///
    /// # Panics
    ///
    /// When there are no runs.
    #[must_use]
    pub fn percentile(&self, share: f64) -> Duration {
        let last = self.sorted.len().checked_sub(1).expect("a timed run");
        self.sorted[(last as f64 * share).round() as usize]
    }

    /// The time in the middle.
    ///
    /// # Panics
    ///
    /// When there are no runs.
    #[must_use]
    pub fn median(&self) -> Duration {
        self.percentile(0.5)
    }
}

impl FromIterator<Duration> for Timings {
    fn from_iter<I: IntoIterator<Item = Duration>>(times: I) -> Self {
        let mut sorted: Vec<Duration> = times.into_iter().collect();
        sorted.sort_unstable();
        Self { sorted }
    }
}

/// `duration` in microseconds.
#[must_use]
pub fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e6
}

/// `duration` in milliseconds.
#[must_use]
pub fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e3
}
