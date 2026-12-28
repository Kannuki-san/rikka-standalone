use std::collections::VecDeque;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};

use ash::vk;
use gpu_allocator::MemoryLocation;
use rikka_nt_bias::Biased;
use rikka_sync::Mutex;

use super::resource::LONGEST_CONSTANTS;
use crate::gpu::{Buffer, Device, Error, ShortDescriptor, Timeline};

#[derive(Debug)]
#[repr(align(64))]
pub(in crate::driver) struct Place {
    pub(in crate::driver) raw: vk::Buffer,
    pub(in crate::driver) offset: u64,
    pub(in crate::driver) address: u64,
    mapped: Option<NonZeroU64>,
    pub(in crate::driver) constants: Option<ShortDescriptor>,
}

impl Place {
    pub(in crate::driver) fn mapped(&self) -> Option<u64> {
        self.mapped.map(NonZeroU64::get)
    }

    pub(in crate::driver) fn hint(&self) -> usize {
        std::ptr::from_ref(self) as usize
    }
}

fn prefetch(place: &Place) {
    use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
    unsafe { _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(place).cast()) };
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct Kind {
    pub(in crate::driver) usage: vk::BufferUsageFlags,
    pub(in crate::driver) location: MemoryLocation,
    pub(in crate::driver) has_constants: bool,
}

#[derive(Debug)]
struct Block {
    buffer: Buffer,
    places: Box<[Place]>,
}

#[derive(Debug)]
struct Places {
    blocks: Vec<Block>,
    latest: &'static Place,
    left: VecDeque<Move>,
    waiting: VecDeque<(u64, &'static Place)>,
    free: Vec<&'static Place>,
}

#[derive(Clone, Copy, Debug)]
struct Move {
    before: &'static Place,
    next: &'static Place,
}

#[derive(Debug)]
#[repr(align(64))]
struct Alone<T>(T);

#[derive(Debug)]
pub(in crate::driver) struct Storage {
    len: u64,
    kind: Kind,
    places: Biased<Places>,
    current: Alone<AtomicPtr<Place>>,
}

impl Block {
    fn new(device: &Device, len: u64, count: u64, kind: Kind) -> Result<Self, Error> {
        const ALIGNMENT: u64 = 256;
        let step = len.next_multiple_of(ALIGNMENT);
        let whole = if count == 1 { len } else { step * count };
        let buffer = Buffer::reachable(device, whole, kind.usage, kind.location)?;
        let places = (0..count)
            .map(|index| place_in(device, &buffer, index * step, len, kind))
            .collect();
        Ok(Self { buffer, places })
    }

    fn places(&self) -> impl Iterator<Item = &'static Place> + use<> {
        let places: &'static [Place] = unsafe { &*std::ptr::from_ref(&*self.places) };
        places.iter()
    }
}

impl Storage {
    pub(in crate::driver) fn new(device: &Device, len: u64, kind: Kind) -> Result<Self, Error> {
        let block = Block::new(device, len, 1, kind)?;
        let place = block.places().next().ok_or(Error::NoGpu)?;
        Ok(Self {
            len,
            kind,
            places: Biased::new(Places {
                blocks: vec![block],
                latest: place,
                left: VecDeque::new(),
                waiting: VecDeque::new(),
                free: Vec::new(),
            }),
            current: Alone(AtomicPtr::new(std::ptr::from_ref(place).cast_mut())),
        })
    }

    pub(in crate::driver) fn place(&self) -> &'static Place {
        unsafe { &*self.current.0.load(Ordering::Acquire) }
    }

    pub(in crate::driver) fn latest(&self) -> &'static Place {
        self.places.lock().latest
    }

    pub(in crate::driver) fn renew(
        &self,
        device: &Device,
        releases: &Releases,
        post: impl FnOnce(&'static Place) -> u64,
    ) -> Result<&'static Place, Error> {
        let next = self.leave(device, releases)?;
        self.follow(post);
        Ok(next)
    }

    pub(in crate::driver) fn leave(
        &self,
        device: &Device,
        releases: &Releases,
    ) -> Result<&'static Place, Error> {
        const AHEAD: usize = 4;
        let places = &mut *self.places.lock();
        let is_free = places
            .waiting
            .front()
            .is_some_and(|(work, _)| releases.is_released(*work));
        if let Some((_, later)) = places.waiting.get(AHEAD) {
            prefetch(later);
        }
        let next = if is_free && let Some((_, place)) = places.waiting.pop_front() {
            place
        } else {
            if places.free.is_empty() {
                self.grow(device, places)?;
            }
            places.free.pop().ok_or(Error::NoGpu)?
        };
        let before = std::mem::replace(&mut places.latest, next);
        places.left.push_back(Move { before, next });
        Ok(next)
    }

    pub(in crate::driver) fn follow(&self, post: impl FnOnce(&'static Place) -> u64) {
        let places = &mut *self.places.lock();
        if let Some(Move { before, next }) = places.left.pop_front() {
            places.waiting.push_back((post(next), before));
        }
    }

    fn grow(&self, device: &Device, places: &mut Places) -> Result<(), Error> {
        const LARGEST_BLOCK: u64 = 4 << 20;
        let known = places.waiting.len() as u64 + 1;
        let count = known.min(LARGEST_BLOCK / self.len.max(1)).max(1);
        let block = Block::new(device, self.len, count, self.kind)?;
        places.free.extend(block.places());
        places.blocks.push(block);
        Ok(())
    }

    pub(in crate::driver) fn move_to(&self, place: &'static Place) {
        let place = std::ptr::from_ref(place).cast_mut();
        self.current.0.store(place, Ordering::Release);
    }

    pub(in crate::driver) fn destroy(self, device: &Device) {
        for block in self.places.into_inner().blocks {
            block.buffer.destroy(device);
        }
    }
}

#[derive(Debug)]
pub(in crate::driver) struct Releases {
    timeline: Arc<Timeline>,
    submissions: Mutex<VecDeque<(u64, u64)>>,
    released: AtomicU64,
}

impl Releases {
    pub(in crate::driver) fn new(timeline: Arc<Timeline>) -> Self {
        Self {
            timeline,
            submissions: Mutex::default(),
            released: AtomicU64::new(0),
        }
    }

    pub(in crate::driver) fn timeline(&self) -> &Arc<Timeline> {
        &self.timeline
    }

    pub(in crate::driver) fn submitted(&self, submission: u64, work: u64) {
        let mut submissions = self.submissions.lock();
        submissions.push_back((submission, work));
        self.settle(&mut submissions, self.timeline.known_finished());
    }

    pub(in crate::driver) fn is_released(&self, work: u64) -> bool {
        if self.released.load(Ordering::Relaxed) >= work {
            return true;
        }
        let mut submissions = self.submissions.lock();
        if submissions.front().is_none_or(|(_, last)| *last < work) && submissions.len() < 2 {
            return self.released.load(Ordering::Relaxed) >= work;
        }
        self.settle(&mut submissions, self.timeline.finished());
        self.released.load(Ordering::Relaxed) >= work
    }

    fn settle(&self, submissions: &mut VecDeque<(u64, u64)>, finished: u64) {
        while let Some((_, last)) =
            submissions.pop_front_if(|(submission, _)| *submission <= finished)
        {
            self.released.store(last, Ordering::Relaxed);
        }
    }
}

fn place_in(device: &Device, block: &Buffer, offset: u64, len: u64, kind: Kind) -> Place {
    let address = block.address + offset;
    Place {
        raw: block.raw,
        offset,
        address,
        mapped: block
            .mapped
            .and_then(|mapped| NonZeroU64::new(mapped + offset)),
        constants: kind.has_constants.then_some(()).and_then(|()| {
            let descriptor = device.descriptors.buffer(
                vk::DescriptorType::UNIFORM_BUFFER,
                address,
                len.min(LONGEST_CONSTANTS),
                vk::Format::UNDEFINED,
            );
            descriptor.short()
        }),
    }
}
