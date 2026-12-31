use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Holds back what would pass a number of messages within a sliding span of time.
#[derive(Debug)]
pub struct Pace {
    most: usize,
    within: Duration,
    sent: VecDeque<Instant>,
}

impl Pace {
    #[must_use]
    pub fn new(most: usize, within: Duration) -> Pace {
        Pace {
            most,
            within,
            sent: VecDeque::with_capacity(most),
        }
    }

    /// When the next message may go, or nothing when it may go now.
    pub fn held_until(&mut self, now: Instant) -> Option<Instant> {
        while self
            .sent
            .front()
            .is_some_and(|sent| *sent + self.within <= now)
        {
            self.sent.pop_front();
        }
        match self.sent.len() < self.most {
            true => None,
            false => self.sent.front().map(|sent| *sent + self.within),
        }
    }

    pub fn sent(&mut self, now: Instant) {
        self.sent.push_back(now);
    }
}
