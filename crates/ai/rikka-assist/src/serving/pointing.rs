use std::collections::VecDeque;

use rikka_sync::Mutex;
use tokio::sync::Notify;

#[derive(Debug, Default)]
pub(crate) struct Pointings {
    waiting: Mutex<VecDeque<String>>,
    arrived: Notify,
}

impl Pointings {
    pub(crate) fn add(&self, place: String) {
        self.waiting.lock().push_back(place);
        self.arrived.notify_one();
    }

    pub(crate) async fn next(&self) -> String {
        loop {
            let arrived = self.arrived.notified();
            if let Some(place) = self.waiting.lock().pop_front() {
                return place;
            }
            arrived.await;
        }
    }
}
