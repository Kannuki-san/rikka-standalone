use std::collections::VecDeque;
use std::fmt::Debug;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use rikka_nt_kernel::subsystem::performance_counter;
use rikka_sync::{Condvar, Mutex};

use super::painter::Painter;
use super::stage;
use crate::gpu::Device;
use crate::swapchain::refresh_rate;

pub(super) trait Moves: Debug + Send + Sync {
    fn step(&self, now: i64) -> bool;
}

#[derive(Debug, Default)]
struct Tasks {
    windows: VecDeque<u64>,
    moving: Vec<Weak<dyn Moves>>,
}

#[derive(Debug, Default)]
struct Composer {
    tasks: Mutex<Tasks>,
    arrived: Condvar,
}

pub(super) fn until_next_picture() -> Duration {
    const TICKS_IN_SECOND: i64 = 10_000_000;
    const NANOSECONDS_IN_TICK: u64 = 100;
    const THOUSANDTHS: i64 = 1000;
    let frame = TICKS_IN_SECOND * THOUSANDTHS / i64::from(refresh_rate());
    let left = frame - performance_counter() % frame;
    Duration::from_nanos(left as u64 * NANOSECONDS_IN_TICK)
}

impl Composer {
    fn run(&self, mut painter: Painter) {
        loop {
            while let Some(window) = self.next_window() {
                stage::paint(&mut painter, window);
            }
            let tasks = self.tasks.lock();
            if !tasks.windows.is_empty() {
                continue;
            }
            if tasks.moving.is_empty() {
                drop(self.arrived.wait(tasks));
                continue;
            }
            let (mut tasks, _) = self.arrived.wait_timeout(tasks, until_next_picture());
            if tasks.windows.is_empty() {
                let moving = std::mem::take(&mut tasks.moving);
                drop(tasks);
                self.step(moving);
            }
        }
    }

    fn next_window(&self) -> Option<u64> {
        self.tasks.lock().windows.pop_front()
    }

    fn step(&self, moving: Vec<Weak<dyn Moves>>) {
        let now = performance_counter();
        for weak in moving {
            if weak.upgrade().is_some_and(|moves| moves.step(now)) {
                self.add(weak);
            }
        }
    }

    fn add(&self, moves: Weak<dyn Moves>) {
        let mut tasks = self.tasks.lock();
        if !tasks.moving.iter().any(|known| known.ptr_eq(&moves)) {
            tasks.moving.push(moves);
            self.arrived.notify_one();
        }
    }
}

fn composer() -> Option<&'static Composer> {
    static COMPOSER: OnceLock<Option<&'static Composer>> = OnceLock::new();
    static SHARED: OnceLock<Composer> = OnceLock::new();
    *COMPOSER.get_or_init(|| {
        const NAME: &str = "rikka-nt-visuals";
        let painter = Painter::new(Device::current()?)
            .inspect_err(|error| tracing::error!("failed to prepare drawing of visuals: {error}"))
            .ok()?;
        let composer = SHARED.get_or_init(Composer::default);
        rikka_nt_shared::spawn(
            std::thread::Builder::new().name(NAME.to_owned()),
            move || composer.run(painter),
        )
        .inspect_err(|error| tracing::error!("failed to start drawing of visuals: {error}"))
        .ok()?;
        Some(composer)
    })
}

pub(super) fn repaint(window: u64) {
    let Some(composer) = composer() else {
        return;
    };
    let mut tasks = composer.tasks.lock();
    if !tasks.windows.contains(&window) {
        tasks.windows.push_back(window);
        composer.arrived.notify_one();
    }
}

pub(super) fn animate<T: Moves + 'static>(moves: &Arc<T>) {
    if let Some(composer) = composer() {
        let weak = Arc::downgrade(moves);
        composer.add(weak);
    }
}
