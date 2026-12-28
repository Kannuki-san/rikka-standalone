use std::arch::x86_64::__m128i;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};

use ash::vk;
use gpu_allocator::MemoryLocation;
use rikka_nt_kernel::subsystem::{User, Width};
use rikka_nt_shader::NOTE_WORDS;
use rikka_sync::Mutex;
use rustc_hash::FxHashMap;

use super::cores;
use super::device::Owner;
use super::heap::{Contained, Resource};
use super::view::{self, Long, Shown, TargetView};
use crate::driver::result;
use crate::driver::slot::Slot;
use crate::driver::state::sampler_key;
pub(super) use crate::gpu::heaps::HEAD_LEN;
use crate::gpu::heaps::LONG_TEXELS;
use crate::gpu::{Buffer, Descriptor, Device, Error, HeapPlace, Heaps, SamplerKey, put_descriptor};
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
    start: usize,
    stride: usize,
    len: usize,
    reserve_len: u64,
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
        unsafe { std::slice::from_raw_parts(self.at() as *const u8, len.min(self.heap.stride)) }
    }

    fn at(self) -> usize {
        self.heap.descriptors() + self.index * self.heap.stride
    }

    fn write(self, descriptor: &Descriptor) {
        put(descriptor, self.at());
    }

    fn write_range(self, device: &Device, kind: vk::DescriptorType, address: u64, len: u64) {
        if let Some(heaps) = &device.heaps
            && address != 0
            && len != 0
        {
            let room =
                unsafe { std::slice::from_raw_parts_mut(self.at() as *mut u8, heaps.len_of(kind)) };
            heaps.write_range(kind, address, len, room);
        } else {
            self.write(&buffer(device, kind, address, len, vk::Format::UNDEFINED));
        }
    }

    fn note(self, note: Note) {
        let at = self.heap.notes() + self.index * NOTE_LEN;
        unsafe { (at as *mut Note).write_volatile(note) };
    }

    fn leave_unread(self) {
        if let Memory::Host(_) = self.heap.memory {
            self.note(Note::UNREAD);
        }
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
pub(super) struct Note {
    pub(super) counter: u64,
    pub(super) start: u32,
    pub(super) len: u32,
}

impl Note {
    const UNREAD: Self = Self {
        counter: 0,
        start: 0,
        len: u32::MAX,
    };
}

const _: () = assert!(size_of::<Note>() == NOTE_LEN);

struct LongSlot {
    descriptor: Descriptor,
    owner_count: u32,
}

struct LongTexels {
    slots: Vec<LongSlot>,
    known: FxHashMap<Vec<u8>, usize>,
    owned: FxHashMap<u32, Vec<usize>>,
    free: Vec<usize>,
    heaps: Vec<usize>,
}

static LONG: Mutex<Option<LongTexels>> = Mutex::new(None);

fn put(descriptor: &Descriptor, at: usize) {
    unsafe { put_descriptor(descriptor.bytes(), at as *mut u8) };
}

impl LongTexels {
    const NOWHERE: usize = 0;

    fn new(heaps: &Heaps) -> Self {
        let nowhere = LongSlot {
            descriptor: *heaps.nothing(vk::DescriptorType::STORAGE_IMAGE),
            owner_count: 1,
        };
        Self {
            slots: vec![nowhere],
            known: FxHashMap::default(),
            owned: FxHashMap::default(),
            free: Vec::new(),
            heaps: Vec::new(),
        }
    }

    fn add_heap(&mut self, at: usize, step: usize) {
        for (index, slot) in self.slots.iter().enumerate() {
            put(&slot.descriptor, at + index * step);
        }
        self.heaps.push(at);
    }

    fn free_index(&mut self, descriptor: Descriptor) -> Option<usize> {
        let slot = LongSlot {
            descriptor,
            owner_count: 0,
        };
        if let Some(index) = self.free.pop() {
            self.slots[index] = slot;
            return Some(index);
        }
        if self.slots.len() == LONG_TEXELS {
            return None;
        }
        self.slots.push(slot);
        Some(self.slots.len() - 1)
    }

    fn index(&mut self, long: &Long, step: usize) -> usize {
        let bytes = long.descriptor.bytes();
        let index = if let Some(known) = self.known.get(bytes) {
            *known
        } else {
            let Some(index) = self.free_index(long.descriptor) else {
                tracing::error!("too many views of texels of 64 bits");
                return Self::NOWHERE;
            };
            self.known.insert(bytes.to_vec(), index);
            for heap in &self.heaps {
                put(&long.descriptor, heap + index * step);
            }
            index
        };
        let owned = self.owned.entry(long.owner).or_default();
        if !owned.contains(&index) {
            owned.push(index);
            self.slots[index].owner_count += 1;
        }
        index
    }

    fn forget(&mut self, owner: u32) {
        for index in self.owned.remove(&owner).into_iter().flatten() {
            let slot = &mut self.slots[index];
            slot.owner_count -= 1;
            if slot.owner_count == 0 {
                self.known.remove(slot.descriptor.bytes());
                self.free.push(index);
            }
        }
    }
}

pub(super) fn forget_long_texels(owner: u32) {
    if let Some(long) = LONG.lock().as_mut() {
        long.forget(owner);
    }
}

pub(super) fn buffer(
    device: &Device,
    kind: vk::DescriptorType,
    address: u64,
    len: u64,
    format: vk::Format,
) -> Descriptor {
    match &device.heaps {
        Some(heaps) => heaps.buffer(kind, address, len, format),
        None => device.descriptors.buffer(kind, address, len, format),
    }
}

pub(super) fn nothing(device: &Device, kind: vk::DescriptorType) -> &Descriptor {
    match &device.heaps {
        Some(heaps) => heaps.nothing(kind),
        None => device.descriptors.nothing(kind),
    }
}

pub(super) fn sampler(device: &Device, key: &SamplerKey) -> Result<Descriptor, Error> {
    match &device.heaps {
        Some(heaps) => {
            let descriptor = heaps.sampler(key)?;
            if cores::remembers() {
                cores::remember_sampler(&descriptor, device.sampler(key)?);
            }
            Ok(descriptor)
        }
        None => {
            let sampler = device.sampler(key)?;
            let descriptor = device.descriptors.sampler(&sampler);
            if cores::remembers() {
                cores::remember_sampler(&descriptor, sampler);
            }
            Ok(descriptor)
        }
    }
}

pub(super) fn len_of(device: &Device, kind: vk::DescriptorType) -> usize {
    match &device.heaps {
        Some(heaps) => heaps.len_of(kind),
        None => device.descriptors.len_of(kind),
    }
}

impl DescriptorHeap {
    fn base(&self) -> usize {
        match &self.memory {
            Memory::Card(buffer) => buffer.mapped.unwrap_or_default() as usize,
            Memory::Host(bytes) => bytes.as_ptr() as usize,
        }
    }

    fn descriptors(&self) -> usize {
        self.base() + self.start
    }

    fn notes(&self) -> usize {
        self.descriptors() + self.len
    }

    pub(super) fn notes_offset(&self) -> u64 {
        (self.start + self.len) as u64
    }

    pub(super) fn place(&self) -> HeapPlace {
        let end = self.notes_offset();
        let is_for_samplers = self.kind == Kind::Samplers;
        HeapPlace {
            address: self.address(),
            reserve_offset: if is_for_samplers { end } else { 0 },
            reserve_len: self.reserve_len,
            len: if is_for_samplers {
                end + self.reserve_len
            } else {
                end
            },
        }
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
        let layout = device.heaps.as_ref().map(Heaps::layout);
        let stride = match kind {
            Kind::Resources => layout.map_or(device.descriptors.resource_stride, |layout| {
                layout.step as usize
            }),
            Kind::Samplers => len_of(device, vk::DescriptorType::SAMPLER),
            Kind::Targets | Kind::DepthTargets => 0,
        };
        let count = asked.count as usize;
        let len = (stride * count).next_multiple_of(HEAD_LEN as usize);
        let notes_len = if kind == Kind::Resources {
            NOTE_LEN * count
        } else {
            0
        };
        let is_visible = asked.flags & SHADER_VISIBLE != 0;
        let start = match layout.filter(|_| is_visible) {
            Some(_) if kind == Kind::Samplers => 0,
            Some(layout) => layout.resources as usize,
            None => HEAD_LEN as usize,
        };
        let reserve_len = device.heaps.as_ref().map_or(0, |heaps| match kind {
            Kind::Samplers => heaps.sampler_reserve_beside(count),
            _ => heaps.resource_reserve(),
        });
        let behind = if kind == Kind::Samplers {
            reserve_len as usize
        } else {
            notes_len
        };
        let whole = start + len + behind;
        let memory = if is_visible {
            let usage = if layout.is_some() {
                Heaps::usage()
            } else {
                vk::BufferUsageFlags::STORAGE_BUFFER
                    | if kind == Kind::Samplers {
                        vk::BufferUsageFlags::SAMPLER_DESCRIPTOR_BUFFER_EXT
                    } else {
                        vk::BufferUsageFlags::RESOURCE_DESCRIPTOR_BUFFER_EXT
                    }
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
            start,
            reserve_len,
            stride,
            len,
            targets: (0..room(is_target)).map(|_| Mutex::new(None)).collect(),
            shown: (0..room(is_shown)).map(|_| Mutex::new(None)).collect(),
        };
        if kind == Kind::Resources && heap.address() != 0 {
            let notes = heap.address() + heap.notes_offset();
            let kind = vk::DescriptorType::STORAGE_BUFFER;
            let undefined = vk::Format::UNDEFINED;
            let descriptor = buffer(device, kind, notes, notes_len.max(4) as u64, undefined);
            let notes_at = layout.map_or(0, |layout| layout.notes as usize);
            put(&descriptor, heap.base() + notes_at);
            if let Some(heaps) = &device.heaps {
                let layout = heaps.layout();
                let at = heap.base() + layout.long_texels as usize;
                let mut long = LONG.lock();
                long.get_or_insert_with(|| LongTexels::new(heaps))
                    .add_heap(at, layout.step as usize);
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
    if let (Some(layout), Some(long)) = (
        state.gpu.heaps.as_ref().map(Heaps::layout),
        LONG.lock().as_mut(),
    ) {
        let at = heap.base() + layout.long_texels as usize;
        long.heaps.retain(|known| *known != at);
    }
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
    place.leave_unread();
    let kind = vk::DescriptorType::UNIFORM_BUFFER;
    place.write_range(state.gpu, kind, asked.address, asked.len.into());
}

pub(super) fn create_shader_view(owner: Owner, request: User<view::ShaderRequest>, handle: u64) {
    let (Some(state), Some(place), Ok(asked)) = (owner.get(), Place::of(handle), request.read())
    else {
        return;
    };
    let resource = resource_of(asked.resource);
    match view::reading(state.gpu, resource, &asked) {
        Ok(made) => write_view(state.gpu, place, &made),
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
        Ok(made) => write_view(state.gpu, place, &made),
        Err(error) => tracing::error!("failed to make view: {error}"),
    }
    cores::tell(resource, handle);
}

pub(super) fn write(device: &Device, handle: u64, made: &view::Made) {
    if let Some(place) = Place::of(handle) {
        write_view(device, place, made);
    }
}

fn write_view(device: &Device, place: Place, made: &view::Made) {
    place.write(&made.descriptor);
    match (&made.long, &device.heaps) {
        (Some(long), Some(heaps)) => {
            let step = heaps.layout().step as usize;
            let mut known = LONG.lock();
            let known = known.get_or_insert_with(|| LongTexels::new(heaps));
            let index = known.index(long, step);
            place.note(Note {
                counter: index as u64,
                ..Note::default()
            });
        }
        (Some(long), None) => place.write_long(&long.descriptor),
        (None, _) => match made.note {
            Some(note) => place.note(note),
            None => place.leave_unread(),
        },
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
    match sampler(state.gpu, &sampler_key(&words)) {
        Ok(descriptor) => place.write(&descriptor),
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
        copy_notes(from, to, count);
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
        copy_notes(from, to, count);
        return;
    }
    let usual = USUAL_COPY.load(Ordering::Acquire) as *const ();
    let usual: CopySimple = unsafe { std::mem::transmute(usual) };
    usual(owner, count, to, from, kind);
}

#[inline(always)]
fn copy_notes(from: Place, to: Place, count: usize) {
    for index in 0..count {
        let source = (from.heap.notes() + (from.index + index) * NOTE_LEN) as *const Note;
        let note = unsafe { source.read_volatile() };
        if note.len != Note::UNREAD.len {
            to.after(index).note(note);
        }
    }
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
