use std::cell::Cell;
use std::collections::VecDeque;
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;

use rikka_nt_kernel::subsystem::Postponed;
use rikka_sync::{Condvar, Mutex, MutexGuard};

use super::context::Context;
use super::storage::Releases;
use crate::driver::result;
use crate::gpu::{Device, Error, Timeline};

type Unit = MaybeUninit<u128>;

const CHUNK_UNITS: usize = 2048;
const HEADER_UNITS: usize = 1;
const LONGEST_QUEUE: u64 = 256;

type Run<R> = unsafe fn(*mut Unit, Option<&mut R>) -> Result<(), Error>;

pub(in crate::driver) trait Recording: Send + Sized + 'static {
    fn context(&mut self) -> &mut Context;

    fn close(&mut self) {
        self.context().close();
    }
}

impl Recording for Context {
    fn context(&mut self) -> &mut Context {
        self
    }
}

struct Header<R> {
    run: Run<R>,
    units_and_hint: u64,
}

const UNIT_BITS: u32 = 16;

impl<R> Header<R> {
    fn units(&self) -> usize {
        (self.units_and_hint & ((1 << UNIT_BITS) - 1)) as usize
    }

    fn prefetch(&self) {
        use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
        let hint = (self.units_and_hint >> UNIT_BITS) as *const i8;
        unsafe { _mm_prefetch::<_MM_HINT_T0>(hint) };
    }
}

const _: () = assert!(size_of::<Header<Context>>() <= size_of::<Unit>() * HEADER_UNITS);

unsafe fn run<R, W: FnOnce(&mut R) -> Result<(), Error>>(
    at: *mut Unit,
    recording: Option<&mut R>,
) -> Result<(), Error> {
    let work = unsafe { at.cast::<W>().read() };
    recording.map_or(Ok(()), work)
}

struct Chunk<R> {
    memory: Box<[Unit]>,
    used: usize,
    number: u64,
    recording: PhantomData<fn(&mut R)>,
}

impl<R> Chunk<R> {
    fn new() -> Self {
        Self {
            memory: vec![MaybeUninit::uninit(); CHUNK_UNITS].into_boxed_slice(),
            used: 0,
            number: 1,
            recording: PhantomData,
        }
    }

    fn push<W>(&mut self, work: W, hint: usize) -> Result<(), W>
    where
        W: FnOnce(&mut R) -> Result<(), Error> + Send + 'static,
    {
        let units = const {
            let units = HEADER_UNITS + size_of::<W>().div_ceil(size_of::<Unit>());
            assert!(align_of::<W>() <= align_of::<Unit>() && units <= CHUNK_UNITS);
            assert!(CHUNK_UNITS < 1 << UNIT_BITS);
            units
        };
        let Some(room) = self.memory.get_mut(self.used..self.used + units) else {
            return Err(work);
        };
        let at = room.as_mut_ptr();
        unsafe {
            at.cast::<Header<R>>().write(Header {
                run: run::<R, W>,
                units_and_hint: (hint as u64) << UNIT_BITS | units as u64,
            });
            at.add(HEADER_UNITS).cast::<W>().write(work);
        }
        self.used += units;
        Ok(())
    }

    fn run(&mut self, mut recording: Option<&mut R>, mut fail: impl FnMut(Error)) {
        const AHEAD: usize = 8;
        let end = std::mem::take(&mut self.used);
        let memory = self.memory.as_mut_ptr();
        let header = |at: usize| unsafe { memory.add(at).cast::<Header<R>>().read() };
        let mut near = 0;
        let mut look_ahead = || {
            if near < end {
                let header = header(near);
                header.prefetch();
                near += header.units();
            }
        };
        (0..AHEAD).for_each(|_| look_ahead());
        let mut at = 0;
        while at < end {
            look_ahead();
            let header = header(at);
            let done = unsafe {
                let work = memory.add(at + HEADER_UNITS);
                (header.run)(work, recording.as_deref_mut())
            };
            at += header.units();
            if let Err(error) = done {
                fail(error);
            }
        }
    }
}

impl<R> Drop for Chunk<R> {
    fn drop(&mut self) {
        self.run(None, drop);
    }
}

unsafe impl<R> Send for Chunk<R> {}

struct Queue<R> {
    chunks: VecDeque<Chunk<R>>,
    spare: Vec<Chunk<R>>,
    given: u64,
    done: u64,
    waiting: usize,
    is_closed: bool,
}

impl<R> Default for Queue<R> {
    fn default() -> Self {
        Self {
            chunks: VecDeque::new(),
            spare: Vec::new(),
            given: 0,
            done: 0,
            waiting: 0,
            is_closed: false,
        }
    }
}

struct Shared<R> {
    queue: Mutex<Queue<R>>,
    arrived: Condvar,
    finished: Condvar,
    recording: Mutex<R>,
    failure: AtomicU32,
}

impl<R: Recording> Shared<R> {
    fn fail(&self, error: &Error) {
        tracing::error!("driver failed: {error}");
        self.failure.store(result::number(error), Ordering::Relaxed);
    }

    fn serve(&self) {
        let is_idle = |queue: &mut Queue<R>| queue.chunks.is_empty() && !queue.is_closed;
        loop {
            let next = {
                let mut queue = self.arrived.wait_while(self.queue.lock(), is_idle);
                queue.chunks.pop_front()
            };
            let Some(mut chunk) = next else {
                return;
            };
            {
                let mut recording = self.recording.lock();
                NUMBER.set(chunk.number);
                chunk.run(Some(&mut recording), |error| self.fail(&error));
                let context = recording.context();
                context.done = chunk.number;
                if let Err(error) = context.keep_busy() {
                    self.fail(&error);
                }
            }
            let mut queue = self.queue.lock();
            queue.done += 1;
            queue.spare.push(chunk);
            if queue.waiting > 0 {
                self.finished.notify_all();
            }
        }
    }

    fn wait_for(&self, count: u64) {
        let mut queue = self.queue.lock();
        if queue.done >= count {
            return;
        }
        queue.waiting += 1;
        queue = self.finished.wait_while(queue, |queue| queue.done < count);
        queue.waiting -= 1;
    }
}

thread_local! {
    static NUMBER: Cell<u64> = const { Cell::new(0) };
    static WITHIN: Cell<Within> = const { Cell::new(Within::NOTHING) };
}

#[derive(Clone, Copy)]
struct Within {
    recorder: usize,
    recording: *mut (),
    number: u64,
}

impl Within {
    const NOTHING: Self = Self {
        recorder: 0,
        recording: std::ptr::null_mut(),
        number: 0,
    };
}

pub(in crate::driver) struct Recorder<R: Recording> {
    shared: Arc<Shared<R>>,
    chunk: Mutex<Chunk<R>>,
    pub(in crate::driver) releases: Arc<Releases>,
    thread: Option<JoinHandle<()>>,
}

impl<R: Recording> Recorder<R> {
    pub(in crate::driver) fn new(
        device: &'static Device,
        new: impl FnOnce(Context) -> R,
    ) -> std::io::Result<Self> {
        const NAME: &str = "rikka-nt-d3d";
        let timeline = Timeline::new(device).map_err(std::io::Error::other)?;
        let releases = Arc::new(Releases::new(Arc::new(timeline)));
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            arrived: Condvar::default(),
            finished: Condvar::default(),
            recording: Mutex::new(new(Context::new(device, releases.clone()))),
            failure: AtomicU32::new(0),
        });
        let served = shared.clone();
        let thread = rikka_nt_shared::spawn(
            std::thread::Builder::new().name(NAME.to_owned()),
            move || served.serve(),
        )?;
        Ok(Self {
            shared,
            chunk: Mutex::new(Chunk::new()),
            releases,
            thread: Some(thread),
        })
    }

    pub(in crate::driver) fn timeline(&self) -> &Arc<Timeline> {
        self.releases.timeline()
    }

    pub(in crate::driver) fn post<W>(&self, work: W) -> u64
    where
        W: FnOnce(&mut R) -> Result<(), Error> + Send + 'static,
    {
        self.post_near(0, work)
    }

    pub(in crate::driver) fn post_near<W>(&self, hint: usize, work: W) -> u64
    where
        W: FnOnce(&mut R) -> Result<(), Error> + Send + 'static,
    {
        if let Some(within) = self.within() {
            let recording = unsafe { &mut *within.recording.cast::<R>() };
            if let Err(error) = work(recording) {
                self.shared.fail(&error);
            }
            return within.number;
        }
        let mut chunk = self.chunk.lock();
        if let Err(work) = chunk.push(work, hint) {
            self.give(&mut chunk);
            if chunk.push(work, hint).is_err() {
                unreachable!("work fits an empty chunk");
            }
        }
        chunk.number
    }

    fn within(&self) -> Option<Within> {
        let within = WITHIN.get();
        (within.recorder == self.address()).then_some(within)
    }

    fn address(&self) -> usize {
        Arc::as_ptr(&self.shared) as usize
    }

    pub(in crate::driver) fn is_within(&self) -> bool {
        self.within().is_some()
    }

    pub(in crate::driver) fn note_failure(&self, number: u32) {
        self.shared.failure.store(number, Ordering::Relaxed);
    }

    pub(in crate::driver) fn post_call(&self, call: impl FnOnce() + Send + 'static) {
        let recorder = self.address();
        self.post(move |recording| {
            WITHIN.set(Within {
                recorder,
                recording: std::ptr::from_mut(recording).cast(),
                number: NUMBER.get(),
            });
            call();
            WITHIN.set(Within::NOTHING);
            Ok(())
        });
    }

    pub(in crate::driver) fn post_calls(&self, postponed: &Postponed) {
        if let Some(calls) = postponed.take() {
            self.post_call(|| calls.make());
        }
        if postponed.is_full() {
            self.hand_over();
            postponed.move_on();
        }
    }

    fn give(&self, chunk: &mut Chunk<R>) -> u64 {
        let given = {
            let mut queue = self.shared.queue.lock();
            if chunk.used == 0 {
                return queue.given;
            }
            queue.given += 1;
            let mut empty = queue.spare.pop().unwrap_or_else(Chunk::new);
            empty.number = queue.given + 1;
            queue.chunks.push_back(std::mem::replace(chunk, empty));
            queue.given
        };
        self.shared.arrived.notify_one();
        self.shared.wait_for(given.saturating_sub(LONGEST_QUEUE));
        given
    }

    pub(in crate::driver) fn hand_over(&self) -> u64 {
        self.give(&mut self.chunk.lock())
    }

    pub(in crate::driver) fn finish(&self, work: u64) {
        let is_held_back = self.chunk.lock().number == work;
        if is_held_back {
            self.hand_over();
        }
        self.shared.wait_for(work);
    }

    pub(in crate::driver) fn settled(&self) -> MutexGuard<'_, R> {
        let given = self.hand_over();
        self.shared.wait_for(given);
        self.shared.recording.lock()
    }

    pub(in crate::driver) fn take_failure(&self) -> Option<u32> {
        let failure = &self.shared.failure;
        if failure.load(Ordering::Relaxed) == 0 {
            return None;
        }
        Some(failure.swap(0, Ordering::Relaxed)).filter(|number| *number != 0)
    }
}

impl<R: Recording> Drop for Recorder<R> {
    fn drop(&mut self) {
        self.settled().close();
        self.shared.queue.lock().is_closed = true;
        self.shared.arrived.notify_one();
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("recording thread panicked");
        }
    }
}
