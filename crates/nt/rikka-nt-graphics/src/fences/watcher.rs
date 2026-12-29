use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use rikka_sync::{Condvar, Mutex};
use rikka_vulkan::vk;

use super::Fence;
use super::common::Reach;
use crate::gpu::Device;

#[derive(Debug)]
pub(super) struct Watcher(Arc<Watched>);

#[derive(Debug)]
struct Watched {
    targets: Mutex<BTreeSet<u64>>,
    arrived: Condvar,
    is_over: AtomicBool,
    reach: Reach,
}

impl Watched {
    fn first(&self) -> Option<u64> {
        self.targets.lock().first().copied()
    }

    fn is_over(&self) -> bool {
        self.is_over.load(Ordering::Acquire)
    }

    fn next(&self) -> Option<u64> {
        let targets = self.targets.lock();
        let is_idle = |targets: &mut BTreeSet<u64>| targets.is_empty() && !self.is_over();
        let targets = self.arrived.wait_while(targets, is_idle);
        targets.first().copied().filter(|_| !self.is_over())
    }

    fn serve(&self, device: &Device, semaphore: vk::Semaphore, fence: &Weak<Fence>) {
        while let Some(target) = self.next() {
            let is_handed_over = self.reach.with(|progress| {
                progress.wait_until(|value| {
                    value >= target || self.is_over() || self.first() < Some(target)
                });
                progress.value() >= target
            });
            if !is_handed_over {
                continue;
            }
            device.wait_for(semaphore, target);
            self.targets.lock().retain(|other| *other > target);
            if let Some(fence) = fence.upgrade() {
                fence.settle();
            }
        }
        unsafe { device.raw.destroy_semaphore(semaphore) };
    }
}

impl Watcher {
    pub(super) fn start(
        device: &'static Device,
        semaphore: vk::Semaphore,
        reach: Reach,
        fence: Weak<Fence>,
    ) -> std::io::Result<Self> {
        const NAME: &str = "rikka-nt-fence";
        let watched = Arc::new(Watched {
            targets: Mutex::default(),
            arrived: Condvar::default(),
            is_over: AtomicBool::new(false),
            reach,
        });
        let served = watched.clone();
        rikka_nt_shared::spawn(
            std::thread::Builder::new().name(NAME.to_owned()),
            move || served.serve(device, semaphore, &fence),
        )?;
        Ok(Self(watched))
    }

    pub(super) fn add(&self, target: u64) {
        self.0.targets.lock().insert(target);
        self.0.arrived.notify_all();
        self.0.reach.with(super::common::Progress::nudge);
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.0.is_over.store(true, Ordering::Release);
        drop(self.0.targets.lock());
        self.0.arrived.notify_all();
        self.0.reach.with(super::common::Progress::nudge);
    }
}
