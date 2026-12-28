use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

#[derive(Clone, Default)]
pub(crate) struct Leases(Arc<watch::Sender<usize>>);

pub(crate) struct Lease(Leases);

impl Leases {
    pub(crate) fn lease(&self) -> Lease {
        self.0.send_modify(|held| *held += 1);
        Lease(self.clone())
    }

    pub(crate) fn is_used(&self) -> bool {
        *self.0.borrow() > 0
    }

    pub(crate) async fn unused_for(&self, span: Duration) {
        let mut held = self.0.subscribe();
        loop {
            let _ = held.wait_for(|held| *held == 0).await;
            let leased = held.wait_for(|held| *held > 0);
            if tokio::time::timeout(span, leased).await.is_err() {
                return;
            }
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.0.send_modify(|held| *held -= 1);
    }
}
