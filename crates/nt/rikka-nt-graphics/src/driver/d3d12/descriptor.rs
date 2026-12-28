use std::arch::x86_64::__m128i;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};

use ash::vk;
use gpu_allocator::MemoryLocation;
use rikka_nt_kernel::subsystem::{User, Width};
use rikka_nt_shader::NOTE_WORDS;
use rikka_sync::Mutex;

use super::cores;
use super::device::Owner;
use super::heap::{Contained, Resource};
use super::view::{self, Shown, TargetView};
use crate::driver::result;
use crate::driver::slot::Slot;
use crate::driver::state::sampler_key;
use crate::gpu::{Buffer, Descriptor, Error};
use crate::kmt::structures;

structures! {
    CreateHeap {
        kind: u32,
        count: u32,
        flags: u32,
        mask: u32,
    }
    ConstantView {
        address: u64,
        len: u32,
        end: u32,
    }
}

const STEP_BITS: u32 = rikka_nt_shader::HANDLE_STEP_BITS;
const HEAP_BITS: u32 = 40;
const MOST_HEAPS: usize = 0x1_0000;
pub(super) const HEAD_LEN: u64 = 256;
const NOTE_LEN: usize = NOTE_WORDS as usize * 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Resources,
    Samplers,
    Targets,
    DepthTargets,
}

#[derive(Debug)]
enum Memory {
    Card(Buffer),
    Host(Box<[u128]>),
}

#[derive(Debug)]
pub(super) struct DescriptorHeap {
    number: usize,
    kind: Kind,
    memory: Memory,
    stride: usize,
    len: usize,
    targets: Box<[Mutex<Option<TargetView>>]>,
    shown: Box<[Mutex<Option<Shown>>]>,
}

static HEAPS: [AtomicPtr<DescriptorHeap>; MOST_HEAPS] =
    [const { AtomicPtr::new(std::ptr::null_mut()) }; MOST_HEAPS];

#[derive(Clone, Copy, Debug)]
pub(super) struct Place {
    pub(super) heap: &'static DescriptorHeap,
    pub(super) index: usize,
}

pub(super) fn index_of(handle: u64) -> u32 {
    ((handle & ((1 << HEAP_BITS) - 1)) >> STEP_BITS) as u32
}

impl Place {
    pub(super) fn of(handle: u64) -> Option<Self> {
        let number = (handle >> HEAP_BITS) as usize;
        let heap = HEAPS.get(number)?.load(Ordering::Acquire);
        Some(Self {
            heap: unsafe { heap.as_ref()? },
            index: index_of(handle) as usize,
        })
    }

    fn after(self, count: usize) -> Self {
        Self {
            index: self.index + count,
            ..self
        }
    }

    pub(super) fn bytes(self, len: usize) -> &'static [u8] {
        let at = self.heap.descriptors() + self.index * self.heap.stride;
        unsafe { std::slice::from_raw_parts(at as *const u8, len.min(self.heap.stride)) }
    }

    fn write(self, descriptor: &Descriptor) {
        let bytes = descriptor.bytes();
        let at = self.heap.descriptors() + self.index * self.heap.stride;
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len());
        }
    }

    fn note(self, note: Note) {
        let at = self.heap.notes() + self.index * NOTE_LEN;
        unsafe { (at as *mut Note).write_volatile(note) };
    }

    fn write_long(self, descriptor: &Descriptor) {
        let bytes = descriptor.bytes();
        let at = self.heap.notes() + self.index * NOTE_LEN;
        let len = bytes.len().min(NOTE_LEN);
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, len) };
    }

    fn show(self, shown: Option<Shown>) {
        if let Some(to) = self.heap.shown.get(self.index) {
            *to.lock() = shown;
        }
    }

    pub(super) fn shown(self) -> Option<Shown> {
        *self.heap.shown.get(self.index)?.lock()
    }

    pub(super) fn target(self) -> Option<TargetView> {
        *self.heap.targets.get(self.index)?.lock()
    }
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Note {
    counter: u64,
    start: u32,
    len: u32,
}

const _: () = assert!(size_of::<Note>() == NOTE_LEN);

impl DescriptorHeap {
    fn base(&self) -> usize {
        match &self.memory {
            Memory::Card(buffer) => buffer.mapped.unwrap_or_default() as usize,
            Memory::Host(bytes) => bytes.as_ptr() as usize,
        }
    }

    fn descriptors(&self) -> usize {
        self.base() + HEAD_LEN as usize
    }

    fn notes(&self) -> usize {
        self.descriptors() + self.len
    }

    pub(super) fn notes_offset(&self) -> u64 {
        HEAD_LEN + self.len as u64
    }

    pub(super) fn address(&self) -> u64 {
        match &self.memory {
            Memory::Card(buffer) => buffer.address,
            Memory::Host(_) => 0,
        }
    }

    pub(super) fn kind(&self) -> Kind {
        self.kind
    }

    fn handle(&self) -> u64 {
        (self.number as u64) << HEAP_BITS
    }
}

fn free_number() -> Option<usize> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    (0..MOST_HEAPS)
        .map(|_| NEXT.fetch_add(1, Ordering::Relaxed) as usize % MOST_HEAPS)
        .find(|number| *number != 0 && HEAPS[*number].load(Ordering::Relaxed).is_null())
}

pub(super) fn create(owner: Owner, request: User<CreateHeap>, slot: Slot<DescriptorHeap>) -> u32 {
    const SHADER_VISIBLE: u32 = 2;
    let made = || -> Result<(), Error> {
        let asked = request.read().map_err(Error::from)?;
        let device = owner.get().ok_or(Error::NoGpu)?.gpu;
        let kind = match asked.kind {
            0 => Kind::Resources,
            1 => Kind::Samplers,
            2 => Kind::Targets,
            _ => Kind::DepthTargets,
        };
        let descriptors = &device.descriptors;
        let stride = match kind {
            Kind::Resources => descriptors.resource_stride,
            Kind::Samplers => descriptors.len_of(vk::DescriptorType::SAMPLER),
            Kind::Targets | Kind::DepthTargets => 0,
        };
        let count = asked.count as usize;
        let len = (stride * count).next_multiple_of(HEAD_LEN as usize);
        let notes_len = if kind == Kind::Resources {
            NOTE_LEN * count
        } else {
            0
        };
        let whole = HEAD_LEN as usize + len + notes_len;
        let memory = if asked.flags & SHADER_VISIBLE != 0 {
            let usage = vk::BufferUsageFlags::STORAGE_BUFFER
                | if kind == Kind::Samplers {
                    vk::BufferUsageFlags::SAMPLER_DESCRIPTOR_BUFFER_EXT
                } else {
                    vk::BufferUsageFlags::RESOURCE_DESCRIPTOR_BUFFER_EXT
                };
            let location = MemoryLocation::CpuToGpu;
            Memory::Card(Buffer::new(device, whole as u64, usage, location)?)
        } else {
            Memory::Host(vec![0; whole.div_ceil(size_of::<u128>())].into_boxed_slice())
        };
        let is_shown = kind == Kind::Resources && matches!(memory, Memory::Host(_));
        let is_target = matches!(kind, Kind::Targets | Kind::DepthTargets);
        let room = |wanted: bool| if wanted { count } else { 0 };
        let heap = DescriptorHeap {
            number: free_number().ok_or(Error::NoGpu)?,
            kind,
            memory,
            stride,
            len,
            targets: (0..room(is_target)).map(|_| Mutex::new(None)).collect(),
            shown: (0..room(is_shown)).map(|_| Mutex::new(None)).collect(),
        };
        if kind == Kind::Resources && heap.address() != 0 {
            let notes = heap.address() + heap.notes_offset();
            let kind = vk::DescriptorType::STORAGE_BUFFER;
            let undefined = vk::Format::UNDEFINED;
            let descriptor = descriptors.buffer(kind, notes, notes_len.max(4) as u64, undefined);
            let bytes = descriptor.bytes();
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), heap.base() as *mut u8, bytes.len());
            }
        }
        slot.put(Some(Box::new(heap))).map_err(Error::from)?;
        if let Some(heap) = slot.get() {
            HEAPS[heap.number].store(std::ptr::from_ref(heap).cast_mut(), Ordering::Release);
        }
        Ok(())
    };
    result::made(made())
}

pub(super) fn destroy(owner: Owner, slot: Slot<DescriptorHeap>) {
    let (Some(state), Some(heap)) = (owner.get(), slot.take()) else {
        return;
    };
    HEAPS[heap.number].store(std::ptr::null_mut(), Ordering::Release);
    if let Memory::Card(buffer) = heap.memory {
        buffer.destroy(state.gpu);
    }
}

pub(super) fn step(_owner: Owner, _kind: u32) -> u32 {
    1 << STEP_BITS
}

pub(super) fn start(_owner: Owner, slot: Slot<DescriptorHeap>) -> u64 {
    slot.get().map_or(0, DescriptorHeap::handle)
}

pub(super) fn create_constant_view(owner: Owner, request: User<ConstantView>, handle: u64) {
    let (Some(state), Some(place), Ok(asked)) = (owner.get(), Place::of(handle), request.read())
    else {
        return;
    };
    let kind = vk::DescriptorType::UNIFORM_BUFFER;
    let descriptors = &state.gpu.descriptors;
    if asked.address == 0 {
        place.write(descriptors.nothing(kind));
    } else {
        let undefined = vk::Format::UNDEFINED;
        place.write(&descriptors.buffer(kind, asked.address, asked.len.into(), undefined));
    }
}

pub(super) fn create_shader_view(owner: Owner, request: User<view::ShaderRequest>, handle: u64) {
    let (Some(state), Some(place), Ok(asked)) = (owner.get(), Place::of(handle), request.read())
    else {
        return;
    };
    let resource = resource_of(asked.resource);
    match view::reading(state.gpu, resource, &asked) {
        Ok(made) => write_view(place, &made),
        Err(error) => tracing::error!("failed to make view: {error}"),
    }
}

pub(super) fn create_unordered_view(
    owner: Owner,
    request: User<view::UnorderedRequest>,
    handle: u64,
) {
    let (Some(state), Some(place), Ok(asked)) = (owner.get(), Place::of(handle), request.read())
    else {
        return;
    };
    let resource = resource_of(asked.resource);
    match view::changing(state.gpu, resource, &asked) {
        Ok(made) => write_view(place, &made),
        Err(error) => tracing::error!("failed to make view: {error}"),
    }
    cores::tell(resource, handle);
}

pub(super) fn write(handle: u64, made: &view::Made) {
    if let Some(place) = Place::of(handle) {
        write_view(place, made);
    }
}

fn write_view(place: Place, made: &view::Made) {
    place.write(&made.descriptor);
    match &made.long {
        Some(descriptor) => place.write_long(descriptor),
        None => place.note(Note {
            counter: made.counter,
            start: made.start,
            len: made.len,
        }),
    }
    place.show(made.shown);
}

pub(super) fn resource_of(handle: u64) -> Option<&'static Resource> {
    use rikka_nt_kernel::subsystem::Argument as _;
    Slot::<Resource>::from_raw(handle).get()
}

pub(super) fn create_target_view(owner: Owner, request: User<view::TargetRequest>, handle: u64) {
    if let Ok(asked) = request.read() {
        let resource = resource_of(asked.resource);
        put_target(
            owner,
            handle,
            resource,
            asked.format,
            asked.words,
            asked.kind,
        );
    }
}

pub(super) fn create_depth_view(owner: Owner, request: User<view::DepthRequest>, handle: u64) {
    if let Ok(asked) = request.read() {
        let [level, layer, layers] = asked.words;
        let words = [level, layer, layers, 0];
        let resource = resource_of(asked.resource);
        put_target(owner, handle, resource, asked.format, words, asked.kind);
    }
}

fn put_target(
    owner: Owner,
    handle: u64,
    resource: Option<&'static Resource>,
    format: u32,
    words: [u32; 4],
    kind: u32,
) {
    let (Some(state), Some(place)) = (owner.get(), Place::of(handle)) else {
        return;
    };
    let texture = resource.and_then(|resource| match &resource.contained {
        Contained::Texture(texture) => Some(texture),
        Contained::Bytes(_) => None,
    });
    let made = texture.map(|texture| TargetView::new(state.gpu, texture, format, words, kind));
    match made.transpose() {
        Ok(view) => *place.heap.targets[place.index].lock() = view,
        Err(error) => tracing::error!("failed to make target view: {error}"),
    }
}

pub(super) fn create_sampler(owner: Owner, request: User<User<[u32; 13]>>, handle: u64) {
    let (Some(state), Some(place)) = (owner.get(), Place::of(handle)) else {
        return;
    };
    let read = request
        .cast::<u64>()
        .read()
        .and_then(|at| User::<[u32; 13]>::new(at).read());
    let Ok(words) = read else {
        return;
    };
    match state.gpu.sampler(&sampler_key(&words)) {
        Ok(sampler) => place.write(&state.gpu.descriptors.sampler(&sampler)),
        Err(error) => tracing::error!("failed to make sampler: {error}"),
    }
}

fn copy(from: Place, to: Place, count: usize) {
    let stride = from.heap.stride;
    if stride > 0 {
        let source = from.heap.descriptors() + from.index * stride;
        let target = to.heap.descriptors() + to.index * stride;
        unsafe {
            std::ptr::copy(source as *const u8, target as *mut u8, stride * count);
        }
    }
    if from.heap.kind == Kind::Resources {
        let source = from.heap.notes() + from.index * NOTE_LEN;
        let target = to.heap.notes() + to.index * NOTE_LEN;
        unsafe {
            std::ptr::copy(source as *const u8, target as *mut u8, NOTE_LEN * count);
        }
    }
    if !to.heap.shown.is_empty() {
        for index in 0..count {
            to.after(index).show(from.after(index).shown());
        }
    }
    if !to.heap.targets.is_empty() {
        for index in 0..count {
            let target = from.after(index).target();
            *to.heap.targets[to.index + index].lock() = target;
        }
    }
}

pub(super) fn copy_simple(_owner: Owner, count: u32, to: u64, from: u64, _kind: u32) {
    if let (Some(to), Some(from)) = (Place::of(to), Place::of(from)) {
        copy(from, to, count as usize);
    }
}

static USUAL_COPY: AtomicU64 = AtomicU64::new(0);

type CopySimple = extern "win64" fn(u64, u32, u64, u64, u32);

pub(super) fn quick_copy(usual: u64) -> u64 {
    if Width::of_process() == Width::Narrow {
        return usual;
    }
    USUAL_COPY.store(usual, Ordering::Release);
    copy_quickly as *const () as u64
}

extern "win64" fn copy_quickly(owner: u64, count: u32, to: u64, from: u64, kind: u32) {
    let places = (Place::of(to), Place::of(from));
    if let (Some(to), Some(from)) = places
        && from.heap.kind == Kind::Resources
        && to.heap.shown.is_empty()
        && from.heap.stride.is_multiple_of(size_of::<__m128i>())
    {
        let count = count as usize;
        let stride = from.heap.stride;
        let descriptors = |place: Place| place.heap.descriptors() + place.index * stride;
        copy_blocks(descriptors(from), descriptors(to), stride * count);
        let notes = |place: Place| place.heap.notes() + place.index * NOTE_LEN;
        copy_blocks(notes(from), notes(to), NOTE_LEN * count);
        return;
    }
    let usual = USUAL_COPY.load(Ordering::Acquire) as *const ();
    let usual: CopySimple = unsafe { std::mem::transmute(usual) };
    usual(owner, count, to, from, kind);
}

#[inline(always)]
fn copy_blocks(from: usize, to: usize, len: usize) {
    for at in (0..len).step_by(size_of::<__m128i>()) {
        unsafe {
            let block = ((from + at) as *const __m128i).read_volatile();
            ((to + at) as *mut __m128i).write_volatile(block);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn copy_ranges(
    _owner: Owner,
    to_count: u32,
    to_starts: User<u64>,
    to_lens: User<u32>,
    from_count: u32,
    from_starts: User<u64>,
    from_lens: User<u32>,
    _kind: u32,
) {
    let ranges = |count: u32, starts: User<u64>, lens: User<u32>| {
        (0..count as usize).filter_map(move |index| {
            let start = Place::of(starts.at(index).read().ok()?)?;
            let len = lens
                .given()
                .map_or(Some(1), |lens| lens.at(index).read().ok())?;
            Some((start, len as usize))
        })
    };
    let mut sources = ranges(from_count, from_starts, from_lens);
    let mut source = sources.next();
    for (mut to, mut room) in ranges(to_count, to_starts, to_lens) {
        while room > 0 {
            let Some((from, left)) = source else {
                return;
            };
            let count = room.min(left);
            copy(from, to, count);
            to = to.after(count);
            room -= count;
            source = if left > count {
                Some((from.after(count), left - count))
            } else {
                sources.next()
            };
        }
    }
}
