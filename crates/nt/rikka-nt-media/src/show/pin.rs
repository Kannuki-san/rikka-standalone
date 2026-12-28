use std::marker::PhantomData;
use std::sync::Arc;

use rikka_nt_com::{Class, Guid, HResult, Interface, Outcome, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{Long, User, Width};

use super::filter::{Core, Source, field};
use super::link::{Link, Sample, give_allocator, pin};
use super::listing;
use super::memory::{give_object, give_text};
use super::result::{
    ALREADY_CONNECTED, NO_ACCEPTABLE_TYPES, NOT_CONNECTED, NOT_STOPPED, TYPE_NOT_ACCEPTED,
    WRONG_DIRECTION,
};
use super::seeking::SEEKING;
use crate::kinds::Kind;
use crate::media::Held;

#[derive(Debug)]
pub(super) struct InputPin(pub(super) Arc<Core>);

#[derive(Debug)]
pub(super) struct OutputPin {
    pub(super) core: Arc<Core>,
    pub(super) index: usize,
    pub(super) name: &'static str,
}

impl Class for InputPin {
    const INTERFACES: &'static [&'static Interface] = &[&Methods::<Self>::PIN, &MEMORY_INPUT];
}

impl Class for OutputPin {
    const INTERFACES: &'static [&'static Interface] = &[&Methods::<Self>::PIN, &SEEKING];
}

trait Side: Class {
    const DIRECTION: u32;

    fn name(&self) -> &'static str;

    fn core(&self) -> &Arc<Core>;

    fn connect(&self, own: u64, to: u64, wanted: Option<Kind>) -> Outcome;

    fn receive_connection(&self, from: u64, kind: Kind) -> Outcome;

    fn disconnect(&self) -> bool;

    fn with_peer(&self, work: impl FnOnce(&Held, Kind) -> Outcome) -> Outcome;

    fn accepts(&self, kind: &Kind) -> bool;

    fn kinds(&self) -> Vec<Kind>;
}

impl InputPin {
    pub(super) const NAME: &'static str = "In";
}

impl Side for InputPin {
    const DIRECTION: u32 = 0;

    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn core(&self) -> &Arc<Core> {
        &self.0
    }

    fn connect(&self, _own: u64, _to: u64, _wanted: Option<Kind>) -> Outcome {
        Err(WRONG_DIRECTION)
    }

    fn receive_connection(&self, from: u64, kind: Kind) -> Outcome {
        if self.0.input.lock().is_some() {
            return Err(ALREADY_CONNECTED);
        }
        self.0
            .work
            .learn(Some(&kind))
            .map_err(|_| TYPE_NOT_ACCEPTED)?;
        let source = Arc::new(Source {
            pin: Held::new(from)?,
            kind,
        });
        *self.0.input.lock() = Some(source);
        Ok(HResult::OK)
    }

    fn disconnect(&self) -> bool {
        let gone = self.0.input.lock().take();
        if gone.is_some() && self.0.work.learn(None).is_err() {
            tracing::debug!("failed to forget a stream");
        }
        gone.is_some()
    }

    fn with_peer(&self, work: impl FnOnce(&Held, Kind) -> Outcome) -> Outcome {
        let source = self.0.source()?;
        work(&source.pin, source.kind.clone())
    }

    fn accepts(&self, kind: &Kind) -> bool {
        self.0.work.accepts(kind)
    }

    fn kinds(&self) -> Vec<Kind> {
        self.0.work.accepted()
    }
}

impl OutputPin {
    pub(super) fn link(&self) -> Outcome<Arc<Link>> {
        self.core.link(self.index).ok_or(NOT_CONNECTED)
    }

    fn try_kind(&self, own: u64, to: u64, kind: Kind) -> Outcome<Link> {
        let pin = Held::new(to)?;
        {
            let (_scratch, at) = kind.lent()?;
            pin.call(pin::RECEIVE_CONNECTION, &[own, at])?;
        }
        let room = self.core.work.room(self.index, &kind);
        Link::new(pin, kind, room).inspect_err(|_| {
            let refused = Held::new(to).and_then(|pin| pin.call(pin::DISCONNECT, &[]));
            if let Err(error) = refused {
                tracing::debug!(?error, "failed to take a connection back");
            }
        })
    }
}

impl Side for OutputPin {
    const DIRECTION: u32 = 1;

    fn name(&self) -> &'static str {
        self.name
    }

    fn core(&self) -> &Arc<Core> {
        &self.core
    }

    fn connect(&self, own: u64, to: u64, wanted: Option<Kind>) -> Outcome {
        if self.link().is_ok() {
            return Err(ALREADY_CONNECTED);
        }
        let mut kinds = self.kinds();
        if let Some(wanted) = wanted {
            kinds.retain(|kind| kind.is_wanted_by(&wanted));
            if !kinds.is_empty() && !wanted.block.is_empty() {
                kinds = vec![wanted];
            }
        }
        for kind in kinds {
            match self.try_kind(own, to, kind) {
                Ok(link) => {
                    if let Some(place) = self.core.links.lock().get_mut(self.index) {
                        *place = Some(Arc::new(link));
                    }
                    return Ok(HResult::OK);
                }
                Err(error) => tracing::trace!(?error, self.name, "kind is refused"),
            }
        }
        Err(NO_ACCEPTABLE_TYPES)
    }

    fn receive_connection(&self, _from: u64, _kind: Kind) -> Outcome {
        Err(WRONG_DIRECTION)
    }

    fn disconnect(&self) -> bool {
        let mut links = self.core.links.lock();
        let gone = links.get_mut(self.index).and_then(Option::take);
        drop(links);
        gone.is_some()
    }

    fn with_peer(&self, work: impl FnOnce(&Held, Kind) -> Outcome) -> Outcome {
        let link = self.link()?;
        work(&link.pin, link.kind())
    }

    fn accepts(&self, kind: &Kind) -> bool {
        self.kinds().iter().any(|own| own.is_wanted_by(kind))
    }

    fn kinds(&self) -> Vec<Kind> {
        self.core.work.offered(self.index)
    }
}

struct Methods<S>(PhantomData<S>);

impl<S: Side> Methods<S> {
    const PIN: Interface = Interface {
        id: Guid::new("56a86891-0ad4-11ce-b03a-0020af0ba770"),
        extends: &[],
        methods: || {
            function_table! {
                Connect => connect::<S>,
                ReceiveConnection => receive_connection::<S>,
                Disconnect => disconnect::<S>,
                ConnectedTo => connected_to::<S>,
                ConnectionMediaType => connection_kind::<S>,
                QueryPinInfo => information::<S>,
                QueryDirection => direction::<S>,
                QueryId => name::<S>,
                QueryAccept => accepts::<S>,
                EnumMediaTypes => kinds::<S>,
                QueryInternalConnections => no_connections,
                EndOfStream => end_stream::<S>,
                BeginFlush => begin_flush::<S>,
                EndFlush => end_flush::<S>,
                NewSegment => new_segment,
            }
            .to_vec()
        },
    };
}

fn connect<S: Side>(own: u64, to: u64, wanted: u64) -> u32 {
    let done = || {
        let pin = this::<S>(own)?;
        if !pin.core().is_stopped() {
            return Err(NOT_STOPPED);
        }
        let wanted = match wanted {
            0 => None,
            wanted => Some(Kind::read(wanted)?),
        };
        pin.connect(own, to, wanted)
    };
    status_of(done())
}

fn receive_connection<S: Side>(pin: u64, from: u64, kind: u64) -> u32 {
    let done = || {
        let pin = this::<S>(pin)?;
        if !pin.core().is_stopped() {
            return Err(NOT_STOPPED);
        }
        pin.receive_connection(from, Kind::read(kind)?)
    };
    status_of(done())
}

fn disconnect<S: Side>(pin: u64) -> u32 {
    let done = || {
        let pin = this::<S>(pin)?;
        if !pin.core().is_stopped() {
            return Err(NOT_STOPPED);
        }
        Ok(if pin.disconnect() {
            HResult::OK
        } else {
            HResult::FALSE
        })
    };
    status_of(done())
}

fn connected_to<S: Side>(pin: u64, to: User<u64>) -> u32 {
    let done = || {
        Width::of_process().write(to.address(), 0)?;
        this::<S>(pin)?.with_peer(|peer, _| give_object(peer.address(), to))
    };
    status_of(done())
}

fn connection_kind<S: Side>(pin: u64, to: u64) -> u32 {
    let done = || this::<S>(pin)?.with_peer(|_, kind| kind.write(to));
    status_of(done())
}

fn information<S: Side>(pin: u64, to: User<u64>) -> u32 {
    let done = || {
        let pin = this::<S>(pin)?;
        give_object(pin.core().filter(), to)?;
        let direction = User::<u32>::new(Width::of_process().slot(to.address(), 1));
        direction.write(S::DIRECTION)?;
        direction.at(1).cast::<u8>().write_all(&field(pin.name()))?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn direction<S: Side>(_pin: u64, to: User<u32>) -> u32 {
    let done = || {
        to.write(S::DIRECTION)?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn name<S: Side>(pin: u64, to: User<u64>) -> u32 {
    let done = || give_text(this::<S>(pin)?.name(), to);
    status_of(done())
}

fn accepts<S: Side>(pin: u64, kind: u64) -> u32 {
    let done = || {
        let is_accepted = this::<S>(pin)?.accepts(&Kind::read(kind)?);
        Ok(if is_accepted {
            HResult::OK
        } else {
            HResult::FALSE
        })
    };
    status_of(done())
}

fn kinds<S: Side>(pin: u64, to: User<u64>) -> u32 {
    let done = || listing::give(this::<S>(pin)?.kinds(), 0, to);
    status_of(done())
}

fn no_connections(_pin: u64, _to: u64, _count: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn tell_work<S: Side>(pin: u64, tell: impl FnOnce(&Core)) -> u32 {
    let done = || {
        tell(this::<S>(pin)?.core());
        Ok(HResult::OK)
    };
    status_of(done())
}

fn end_stream<S: Side>(pin: u64) -> u32 {
    tell_work::<S>(pin, |core| core.work.finish())
}

fn begin_flush<S: Side>(pin: u64) -> u32 {
    tell_work::<S>(pin, |core| {
        core.work.begin_flush();
        for link in core.connected() {
            link.begin_flush();
        }
    })
}

fn end_flush<S: Side>(pin: u64) -> u32 {
    tell_work::<S>(pin, |core| {
        core.work.wait_until_halted();
        for link in core.connected() {
            link.end_flush();
        }
        core.work.end_flush();
    })
}

fn new_segment(_pin: u64, _start: Long, _stop: Long, _rate: Long) -> u32 {
    HResult::OK.0
}

const MEMORY_INPUT: Interface = Interface {
    id: Guid::new("56a8689d-0ad4-11ce-b03a-0020af0ba770"),
    extends: &[],
    methods: || {
        function_table! {
            GetAllocator => allocator,
            NotifyAllocator => use_allocator,
            GetAllocatorRequirements => no_requirements,
            Receive => receive,
            ReceiveMultiple => receive_several,
            ReceiveCanBlock => can_block,
        }
        .to_vec()
    },
};

fn allocator(_pin: u64, to: User<u64>) -> u32 {
    status_of(give_allocator(to))
}

fn use_allocator(_pin: u64, _allocator: u64, _is_read_only: u32) -> u32 {
    HResult::OK.0
}

fn no_requirements(_pin: u64, _to: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn receive(pin: u64, sample: u64) -> u32 {
    let done = || this::<InputPin>(pin)?.0.work.receive(&Sample::new(sample)?);
    status_of(done())
}

fn receive_several(pin: u64, samples: User<u64>, count: u32, taken: User<u32>) -> u32 {
    let done = || {
        let work = this::<InputPin>(pin)?.0.work.clone();
        let width = Width::of_process();
        taken.write(0)?;
        for index in 0..count {
            let sample = width.read(width.slot(samples.address(), index as usize))?;
            let result = work.receive(&Sample::new(sample)?)?;
            if result != HResult::OK {
                return Ok(result);
            }
            taken.write(index + 1)?;
        }
        Ok(HResult::OK)
    };
    status_of(done())
}

fn can_block(_pin: u64) -> u32 {
    HResult::OK.0
}
