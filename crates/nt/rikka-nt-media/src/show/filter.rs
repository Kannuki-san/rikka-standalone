use std::fmt::Debug;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use rikka_nt_com::{Class, Foreign, Guid, HResult, Interface, Outcome, make, query, status_of};
use rikka_nt_com::{encoded, text_at, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{Long, User};
use rikka_nt_shared::Mutex;

use super::link::{Link, Room, Sample};
use super::listing;
use super::memory::give_object;
use super::pin::{InputPin, OutputPin};
use super::result::{NO_SUCH_PIN, NOT_CONNECTED};
use super::source::Reading;
use crate::kinds::Kind;
use crate::media::Held;

pub(super) trait Work: Debug + Send + Sync + 'static {
    fn accepts(&self, kind: &Kind) -> bool;

    fn accepted(&self) -> Vec<Kind>;

    fn learn(&self, kind: Option<&Kind>) -> Outcome<()>;

    fn offered(&self, output: usize) -> Vec<Kind>;

    fn room(&self, output: usize, kind: &Kind) -> Room;

    fn begin(&self, core: &Arc<Core>) -> Outcome<()>;

    fn end(&self, core: &Core);

    fn receive(&self, _sample: &Sample) -> Outcome {
        Err(HResult::NOT_IMPLEMENTED)
    }

    fn reading(&self) -> Option<Arc<Reading>> {
        None
    }

    fn finish(&self) {}

    fn begin_flush(&self) {}

    fn wait_until_halted(&self) {}

    fn end_flush(&self) {}
}

const STOPPED: u32 = 0;
const PAUSED: u32 = 1;
const RUNNING: u32 = 2;

#[derive(Debug)]
pub(super) struct Core {
    class: Guid,
    pub(super) work: Arc<dyn Work>,
    filter: AtomicU64,
    graph: Mutex<(u64, String)>,
    clock: Mutex<Option<Arc<Held>>>,
    state: AtomicU32,
    pub(super) input: Mutex<Option<Arc<Source>>>,
    pub(super) links: Mutex<Vec<Option<Arc<Link>>>>,
    pins: Mutex<Vec<Arc<Held>>>,
}

#[derive(Debug)]
pub(super) struct Source {
    pub(super) pin: Held,
    pub(super) kind: Kind,
}

pub(super) trait Filter: Class {
    fn core(&self) -> &Arc<Core>;
}

impl Core {
    pub(super) fn new(class: &str, work: Arc<dyn Work>) -> Arc<Self> {
        Arc::new(Self {
            class: Guid::new(class),
            work,
            filter: AtomicU64::new(0),
            graph: Mutex::default(),
            clock: Mutex::new(None),
            state: AtomicU32::new(STOPPED),
            input: Mutex::new(None),
            links: Mutex::default(),
            pins: Mutex::default(),
        })
    }

    pub(super) fn add_input(self: &Arc<Self>) -> Outcome<()> {
        let pin = Held::adopt(make(Arc::new(InputPin(self.clone())))?);
        self.pins.lock().push(Arc::new(pin));
        Ok(())
    }

    pub(super) fn add_output(self: &Arc<Self>, name: &'static str) -> Outcome<()> {
        let index = {
            let mut links = self.links.lock();
            links.push(None);
            links.len() - 1
        };
        let pin = OutputPin {
            core: self.clone(),
            index,
            name,
        };
        let pin = Held::adopt(make(Arc::new(pin))?);
        self.pins.lock().push(Arc::new(pin));
        Ok(())
    }

    pub(super) fn link(&self, output: usize) -> Option<Arc<Link>> {
        self.links.lock().get(output).cloned().flatten()
    }

    pub(super) fn connected(&self) -> Vec<Arc<Link>> {
        self.links.lock().iter().flatten().cloned().collect()
    }

    pub(super) fn source(&self) -> Outcome<Arc<Source>> {
        self.input.lock().clone().ok_or(NOT_CONNECTED)
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.state.load(Ordering::Acquire) == STOPPED
    }

    pub(super) fn filter(&self) -> u64 {
        self.filter.load(Ordering::Acquire)
    }

    fn stop(&self) {
        if self.state.swap(STOPPED, Ordering::AcqRel) != STOPPED {
            self.work.end(self);
        }
    }

    fn start(self: &Arc<Self>, state: u32) -> Outcome {
        if self.state.swap(state, Ordering::AcqRel) == STOPPED
            && let Err(error) = self.work.begin(self)
        {
            self.state.store(STOPPED, Ordering::Release);
            return Err(error);
        }
        Ok(HResult::OK)
    }

    pub(super) fn close(&self) {
        self.filter.store(0, Ordering::Release);
        self.stop();
        let pins = std::mem::take(&mut *self.pins.lock());
        let links = std::mem::take(&mut *self.links.lock());
        let (input, clock) = (self.input.lock().take(), self.clock.lock().take());
        drop((pins, links, input, clock));
    }
}

pub(super) fn give<F: Filter>(filter: F, id: &Guid, to: User<u64>) -> Outcome {
    let core = filter.core().clone();
    let address = make(Arc::new(filter))?;
    core.filter.store(address, Ordering::Release);
    let outcome = query(address, id, to);
    Foreign::adopt(address).release();
    outcome
}

struct Methods<F>(PhantomData<F>);

pub(super) const fn base<F: Filter>() -> &'static Interface {
    &Methods::<F>::BASE
}

impl<F: Filter> Methods<F> {
    const BASE: Interface = Interface {
        id: Guid::new("56a86895-0ad4-11ce-b03a-0020af0ba770"),
        extends: &[
            Guid::new("0000010c-0000-0000-c000-000000000046"),
            Guid::new("56a86899-0ad4-11ce-b03a-0020af0ba770"),
        ],
        methods: || {
            function_table! {
                GetClassID => class_id::<F>,
                Stop => stop::<F>,
                Pause => pause::<F>,
                Run => run::<F>,
                GetState => state::<F>,
                SetSyncSource => set_clock::<F>,
                GetSyncSource => clock::<F>,
                EnumPins => pins::<F>,
                FindPin => find_pin::<F>,
                QueryFilterInfo => information::<F>,
                JoinFilterGraph => join::<F>,
                QueryVendorInfo => no_vendor,
            }
            .to_vec()
        },
    };
}

pub(super) fn field(text: &str) -> Vec<u8> {
    const UNITS: usize = 128;
    let mut bytes = encoded(text);
    bytes.resize(2 * UNITS, 0);
    let last = bytes.len() - 2;
    bytes[last..].fill(0);
    bytes
}

fn core<F: Filter>(filter: u64) -> Outcome<Arc<Core>> {
    Ok(this::<F>(filter)?.core().clone())
}

fn class_id<F: Filter>(filter: u64, to: User<Guid>) -> u32 {
    let done = || {
        to.write(core::<F>(filter)?.class)?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn stop<F: Filter>(filter: u64) -> u32 {
    let done = || {
        core::<F>(filter)?.stop();
        Ok(HResult::OK)
    };
    status_of(done())
}

fn pause<F: Filter>(filter: u64) -> u32 {
    let done = || core::<F>(filter)?.start(PAUSED);
    status_of(done())
}

fn run<F: Filter>(filter: u64, _start: Long) -> u32 {
    let done = || core::<F>(filter)?.start(RUNNING);
    status_of(done())
}

fn state<F: Filter>(filter: u64, _patience: u32, to: User<u32>) -> u32 {
    let done = || {
        to.write(core::<F>(filter)?.state.load(Ordering::Acquire))?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn set_clock<F: Filter>(filter: u64, clock: u64) -> u32 {
    let done = || {
        let clock = match clock {
            0 => None,
            clock => Some(Arc::new(Held::new(clock)?)),
        };
        let core = core::<F>(filter)?;
        let before = std::mem::replace(&mut *core.clock.lock(), clock);
        drop(before);
        Ok(HResult::OK)
    };
    status_of(done())
}

fn clock<F: Filter>(filter: u64, to: User<u64>) -> u32 {
    let done = || {
        let clock = core::<F>(filter)?.clock.lock().clone();
        give_object(clock.map_or(0, |clock| clock.address()), to)
    };
    status_of(done())
}

fn pins<F: Filter>(filter: u64, to: User<u64>) -> u32 {
    let done = || {
        let pins = core::<F>(filter)?.pins.lock().clone();
        let pins = pins.iter().map(|pin| Held::new(pin.address()));
        listing::give(pins.collect::<Outcome<Vec<_>>>()?, 0, to)
    };
    status_of(done())
}

fn find_pin<F: Filter>(filter: u64, name: u64, to: User<u64>) -> u32 {
    let done = || {
        let name = text_at(name)?;
        let pins = core::<F>(filter)?.pins.lock().clone();
        let found = pins.iter().find(|pin| {
            let input = this::<InputPin>(pin.address()).is_ok_and(|_| name == InputPin::NAME);
            input || this::<OutputPin>(pin.address()).is_ok_and(|pin| name == pin.name)
        });
        match found {
            Some(pin) => give_object(pin.address(), to),
            None => {
                give_object(0, to)?;
                Err(NO_SUCH_PIN)
            }
        }
    };
    status_of(done())
}

fn information<F: Filter>(filter: u64, to: User<u8>) -> u32 {
    let done = || {
        let (graph, name) = core::<F>(filter)?.graph.lock().clone();
        let name = field(&name);
        to.write_all(&name)?;
        give_object(graph, to.byte_offset(name.len()).cast())
    };
    status_of(done())
}

fn join<F: Filter>(filter: u64, graph: u64, name: u64) -> u32 {
    let done = || {
        let name = if name == 0 {
            String::new()
        } else {
            text_at(name)?
        };
        *core::<F>(filter)?.graph.lock() = (graph, name);
        Ok(HResult::OK)
    };
    status_of(done())
}

fn no_vendor(_filter: u64, _to: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}
