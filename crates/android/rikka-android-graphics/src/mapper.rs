use std::cell::Cell;
use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

use rikka_android_cpu::{HostFunction, guest_pointer};
use rikka_android_gralloc::{BufferUsage, Description, FILE_COUNT, NUMBER_COUNT, PixelFormat};

use crate::caches::write_back;
use crate::handle::Handle;
use crate::notes::Notes;

const VERSION: u64 = 5;
const FUNCTIONS: usize = 15;

const NONE: i32 = 0;
const BAD_BUFFER: i32 = 2;
const BAD_VALUE: i32 = 3;
const NO_RESOURCES: i32 = 5;
const UNSUPPORTED: i32 = 7;

const STANDARD: &CStr = c"android.hardware.graphics.common.StandardMetadataType";
const COMPRESSION: &CStr = c"android.hardware.graphics.common.Compression";
const INTERLACED: &CStr = c"android.hardware.graphics.common.Interlaced";
const CHROMA_SITING: &CStr = c"android.hardware.graphics.common.ChromaSiting";
const COMPONENT: &CStr = c"android.hardware.graphics.common.PlaneLayoutComponentType";

const SYNC_START: u64 = 0;
const SYNC_END: u64 = 1 << 2;
const SYNC_BOTH: u64 = 3;
const DMA_BUF_IOCTL_SYNC: libc::c_ulong = 0x4008_6200;

/// A buffer this process has taken in.
struct Imported {
    handle: Box<Handle>,
    mapped: Cell<*mut c_void>,
    is_written: Cell<bool>,
}

impl Imported {
    /// The memory that devices read behind the back of the processor.
    fn uncached(&self) -> Option<Uncached> {
        let description = self.handle.description()?;
        let start = self.mapped.get().cast::<u8>();
        (description.is_uncached_by_devices && !start.is_null()).then_some(Uncached {
            start,
            len: description.len as usize,
        })
    }
}

struct Uncached {
    start: *const u8,
    len: usize,
}

impl Uncached {
    /// Hands over what the processor holds, so that both sides see the same.
    fn settle(&self) {
        write_back(unsafe { std::slice::from_raw_parts(self.start, self.len) });
    }
}

#[repr(C)]
pub(crate) struct Mapper {
    version: u64,
    functions: [u64; FUNCTIONS],
}

/// Hands out the functions that belong to our buffers.
pub(crate) extern "C" fn load(mapper: *mut *const Mapper) -> i32 {
    static MAPPER: OnceLock<Option<Mapper>> = OnceLock::new();
    let made = MAPPER.get_or_init(|| {
        let functions = [
            (import as *const (), 0),
            (free as *const (), 0),
            (transport_size as *const (), 0),
            (lock as *const (), 0),
            (unlock as *const (), 0),
            (flush as *const (), 0),
            (reread as *const (), 0),
            (get_metadata as *const (), 0),
            (get_standard_metadata as *const (), 0),
            (set_metadata as *const (), 0),
            (set_standard_metadata as *const (), 0),
            (list_metadata as *const (), 0),
            (dump as *const (), 0),
            (dump_all as *const (), 0),
            (reserved_region as *const (), 0),
        ];
        let mut pointers = [0; FUNCTIONS];
        for (pointer, (address, words)) in pointers.iter_mut().zip(functions) {
            *pointer = guest_pointer(HostFunction::new(address, words))?;
        }
        Some(Mapper {
            version: VERSION,
            functions: pointers,
        })
    });
    match made {
        Some(made) => {
            unsafe { mapper.write(made) };
            NONE
        }
        None => NO_RESOURCES,
    }
}

/// The handles we give out are the first field of what we keep about them.
static IMPORTED: rikka_sync::Mutex<std::collections::BTreeMap<usize, Kept>> =
    rikka_sync::Mutex::new(std::collections::BTreeMap::new());

struct Kept(Imported);

unsafe impl Send for Kept {}

extern "C" fn import(raw: *const Handle, out: *mut *const Handle) -> i32 {
    let Some(handle) = (unsafe { Handle::at(raw) }) else {
        return BAD_BUFFER;
    };
    let Some(copy) = handle.duplicate() else {
        return NO_RESOURCES;
    };
    let address = &raw const *copy;
    let imported = Imported {
        handle: copy,
        mapped: Cell::new(std::ptr::null_mut()),
        is_written: Cell::new(false),
    };
    IMPORTED.lock().insert(address as usize, Kept(imported));
    unsafe { out.write(address) };
    NONE
}

extern "C" fn free(buffer: *const Handle) -> i32 {
    let Some(Kept(imported)) = IMPORTED.lock().remove(&(buffer as usize)) else {
        return BAD_BUFFER;
    };
    let mapped = imported.mapped.get();
    if let (false, Some(description)) = (mapped.is_null(), imported.handle.description()) {
        unsafe { libc::munmap(mapped, description.len as usize) };
    }
    imported.handle.close();
    NONE
}

extern "C" fn transport_size(_: *const Handle, files: *mut u32, numbers: *mut u32) -> i32 {
    unsafe {
        files.write(FILE_COUNT as u32);
        numbers.write(NUMBER_COUNT as u32);
    }
    NONE
}

fn sync(file: i32, flags: u64) {
    unsafe { libc::ioctl(file, DMA_BUF_IOCTL_SYNC, &raw const flags) };
}

/// Lets the processor see a buffer. `_region` is a rectangle in two words.
extern "C" fn lock(
    buffer: *const Handle,
    usage: u64,
    _start: u64,
    _end: u64,
    fence: i32,
    out: *mut *mut c_void,
) -> i32 {
    if fence >= 0 {
        let mut waiting = libc::pollfd {
            fd: fence,
            events: libc::POLLIN,
            revents: 0,
        };
        unsafe {
            libc::poll(&mut waiting, 1, -1);
            libc::close(fence);
        }
    }
    let usage = BufferUsage(usage);
    let kept = IMPORTED.lock();
    let Some(Kept(imported)) = kept.get(&(buffer as usize)) else {
        return BAD_BUFFER;
    };
    let Some(description) = imported.handle.description() else {
        return BAD_BUFFER;
    };
    let file = imported.handle.files[0];
    if imported.mapped.get().is_null() {
        let mapped = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                description.len as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file,
                0,
            )
        };
        if mapped == libc::MAP_FAILED {
            return NO_RESOURCES;
        }
        imported.mapped.set(mapped);
    }
    sync(file, SYNC_START | SYNC_BOTH);
    unsafe { out.write(imported.mapped.get()) };
    imported
        .is_written
        .set(imported.is_written.get() || usage.is_written());
    let uncached = imported.uncached().filter(|_| usage.is_read());
    drop(kept);
    if let Some(uncached) = uncached {
        uncached.settle();
    }
    NONE
}

extern "C" fn unlock(buffer: *const Handle, fence: *mut i32) -> i32 {
    let kept = IMPORTED.lock();
    let Some(Kept(imported)) = kept.get(&(buffer as usize)) else {
        return BAD_BUFFER;
    };
    sync(imported.handle.files[0], SYNC_END | SYNC_BOTH);
    let is_written = imported.is_written.take();
    let uncached = imported.uncached().filter(|_| is_written);
    drop(kept);
    if let Some(uncached) = uncached {
        uncached.settle();
    }
    unsafe { fence.write(-1) };
    NONE
}

extern "C" fn flush(_: *const Handle) -> i32 {
    NONE
}

extern "C" fn reread(_: *const Handle) -> i32 {
    NONE
}

/// Fills memory of the caller, and counts what would not fit.
struct Destination {
    memory: *mut u8,
    room: usize,
    len: usize,
}

impl Destination {
    fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        if self.len + bytes.len() <= self.room {
            let to = unsafe { self.memory.add(self.len) };
            unsafe { to.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
        }
        self.len += bytes.len();
        self
    }

    fn i32(&mut self, value: i32) -> &mut Self {
        self.bytes(&value.to_le_bytes())
    }

    fn i64(&mut self, value: i64) -> &mut Self {
        self.bytes(&value.to_le_bytes())
    }

    fn text(&mut self, text: &CStr) -> &mut Self {
        self.i64(text.to_bytes().len() as i64)
            .bytes(text.to_bytes())
    }

    fn kind(&mut self, name: &CStr, value: i64) -> &mut Self {
        self.text(name).i64(value)
    }
}

mod standard {
    pub(super) const BUFFER_ID: i64 = 1;
    pub(super) const NAME: i64 = 2;
    pub(super) const WIDTH: i64 = 3;
    pub(super) const HEIGHT: i64 = 4;
    pub(super) const LAYER_COUNT: i64 = 5;
    pub(super) const FORMAT: i64 = 6;
    pub(super) const FOURCC: i64 = 7;
    pub(super) const MODIFIER: i64 = 8;
    pub(super) const USAGE: i64 = 9;
    pub(super) const LEN: i64 = 10;
    pub(super) const PROTECTED: i64 = 11;
    pub(super) const COMPRESSION: i64 = 12;
    pub(super) const INTERLACED: i64 = 13;
    pub(super) const CHROMA_SITING: i64 = 14;
    pub(super) const PLANES: i64 = 15;
    pub(super) const CROP: i64 = 16;
    pub(super) const DATASPACE: i64 = 17;
    pub(super) const BLEND_MODE: i64 = 18;
    pub(super) const FIRST_HDR: i64 = 19;
    pub(super) const LAST_HDR: i64 = 22;
    pub(super) const STRIDE: i64 = 23;
}

/// The parts of a pixel in a plane: what they are, where they begin and how
/// many bits they take.
fn components(format: PixelFormat, plane: usize) -> &'static [(i64, i64, i64)] {
    const LUMA: i64 = 1;
    const BLUE_CHROMA: i64 = 1 << 1;
    const RED_CHROMA: i64 = 1 << 2;
    const RED: i64 = 1 << 10;
    const GREEN: i64 = 1 << 11;
    const BLUE: i64 = 1 << 12;
    const ALPHA: i64 = 1 << 30;
    match (format, plane) {
        (PixelFormat::RGB_565, _) => &[(BLUE, 0, 5), (GREEN, 5, 6), (RED, 11, 5)],
        (PixelFormat::BGRA_8888, _) => &[(BLUE, 0, 8), (GREEN, 8, 8), (RED, 16, 8), (ALPHA, 24, 8)],
        (PixelFormat::RGBX_8888, _) => &[(RED, 0, 8), (GREEN, 8, 8), (BLUE, 16, 8)],
        (PixelFormat::RGBA_FP16, _) => &[
            (RED, 0, 16),
            (GREEN, 16, 16),
            (BLUE, 32, 16),
            (ALPHA, 48, 16),
        ],
        (PixelFormat::RGBA_1010102, _) => &[
            (RED, 0, 10),
            (GREEN, 10, 10),
            (BLUE, 20, 10),
            (ALPHA, 30, 2),
        ],
        (PixelFormat::YCBCR_420_888, 0) | (PixelFormat::YV12, 0) => &[(LUMA, 0, 8)],
        (PixelFormat::YCBCR_420_888, _) => &[(BLUE_CHROMA, 0, 8), (RED_CHROMA, 8, 8)],
        (PixelFormat::YCBCR_P010, 0) => &[(LUMA, 6, 10)],
        (PixelFormat::YCBCR_P010, _) => &[(BLUE_CHROMA, 6, 10), (RED_CHROMA, 22, 10)],
        (PixelFormat::YV12, 1) => &[(RED_CHROMA, 0, 8)],
        (PixelFormat::YV12, _) => &[(BLUE_CHROMA, 0, 8)],
        (PixelFormat::BLOB | PixelFormat::R_8, _) => &[(RED, 0, 8)],
        _ => &[(RED, 0, 8), (GREEN, 8, 8), (BLUE, 16, 8), (ALPHA, 24, 8)],
    }
}

fn write_planes(to: &mut Destination, description: &Description) {
    let format = PixelFormat(description.format);
    let is_split = matches!(
        format,
        PixelFormat::YCBCR_420_888 | PixelFormat::YCBCR_P010 | PixelFormat::YV12
    );
    let planes = &description.planes[..description.plane_count as usize];
    to.i64(planes.len() as i64);
    for (index, (offset, stride)) in planes.iter().enumerate() {
        let parts = components(format, index);
        let share = if is_split && index > 0 { 2 } else { 1 };
        let bits: i64 = match (is_split, format) {
            (true, PixelFormat::YCBCR_420_888) => 8 * share,
            (true, PixelFormat::YCBCR_P010) => 16 * share,
            (true, _) => 8,
            _ => i64::from(format.pixel_len()) * 8,
        };
        to.i64(parts.len() as i64);
        for (kind, start, len) in parts {
            to.kind(COMPONENT, *kind).i64(*start).i64(*len);
        }
        let (width, height) = (i64::from(description.width), i64::from(description.height));
        to.i64(i64::from(*offset))
            .i64(bits)
            .i64(i64::from(*stride))
            .i64(width / share)
            .i64(height / share)
            .i64(i64::from(*stride) * height / share)
            .i64(share)
            .i64(share);
    }
}

extern "C" fn get_standard_metadata(
    buffer: *const Handle,
    kind: i64,
    memory: *mut c_void,
    room: usize,
) -> i32 {
    let Some(handle) = (unsafe { Handle::at(buffer) }) else {
        return -BAD_BUFFER;
    };
    let Some(description) = handle.description() else {
        return -BAD_BUFFER;
    };
    let mut to = Destination {
        memory: memory.cast(),
        room: if memory.is_null() { 0 } else { room },
        len: 0,
    };
    to.kind(STANDARD, kind);
    let notes = || Notes::map(handle.files[1]);
    match kind {
        standard::BUFFER_ID => to.i64(description.identity as i64),
        standard::NAME => to.text(c"buffer"),
        standard::WIDTH => to.i64(description.width.into()),
        standard::HEIGHT => to.i64(description.height.into()),
        standard::LAYER_COUNT => to.i64(description.layers.into()),
        standard::FORMAT => to.i32(description.format),
        standard::FOURCC => to.i32(description.fourcc as i32),
        standard::MODIFIER => to.i64(description.modifier as i64),
        standard::USAGE => to.i64(description.usage as i64),
        standard::LEN => to.i64(description.len as i64),
        standard::PROTECTED => to.i64(0),
        standard::COMPRESSION => to.kind(COMPRESSION, 0),
        standard::INTERLACED => to.kind(INTERLACED, 0),
        standard::CHROMA_SITING => to.kind(CHROMA_SITING, 0),
        standard::PLANES => {
            write_planes(&mut to, &description);
            &mut to
        }
        standard::CROP => {
            to.i64(description.plane_count.into());
            for _ in 0..description.plane_count {
                let (width, height) = (description.width as i32, description.height as i32);
                to.i32(0).i32(0).i32(width).i32(height);
            }
            &mut to
        }
        standard::DATASPACE => to.i32(notes().map_or(0, |notes| notes.dataspace())),
        standard::BLEND_MODE => to.i32(notes().map_or(0, |notes| notes.blend_mode())),
        standard::FIRST_HDR..=standard::LAST_HDR => return 0,
        standard::STRIDE => to.i32(description.pixel_stride() as i32),
        _ => return -UNSUPPORTED,
    };
    to.len as i32
}

extern "C" fn set_standard_metadata(
    buffer: *const Handle,
    kind: i64,
    memory: *const c_void,
    len: usize,
) -> i32 {
    let Some(handle) = (unsafe { Handle::at(buffer) }) else {
        return BAD_BUFFER;
    };
    let header = size_of::<i64>() * 2 + STANDARD.to_bytes().len();
    match kind {
        standard::DATASPACE | standard::BLEND_MODE => {}
        standard::FIRST_HDR..=standard::LAST_HDR => return NONE,
        _ => return UNSUPPORTED,
    }
    if memory.is_null() || len < header + size_of::<i32>() {
        return BAD_VALUE;
    }
    let value = unsafe { memory.byte_add(header).cast::<i32>().read_unaligned() };
    let Some(notes) = Notes::map(handle.files[1]) else {
        return NO_RESOURCES;
    };
    match kind {
        standard::DATASPACE => notes.set_dataspace(value),
        _ => notes.set_blend_mode(value),
    }
    NONE
}

unsafe fn is_standard(name: *const c_char) -> bool {
    !name.is_null() && unsafe { CStr::from_ptr(name) } == STANDARD
}

extern "C" fn get_metadata(
    buffer: *const Handle,
    name: *const c_char,
    kind: i64,
    memory: *mut c_void,
    room: usize,
) -> i32 {
    match unsafe { is_standard(name) } {
        true => get_standard_metadata(buffer, kind, memory, room),
        false => -UNSUPPORTED,
    }
}

extern "C" fn set_metadata(
    buffer: *const Handle,
    name: *const c_char,
    kind: i64,
    memory: *const c_void,
    len: usize,
) -> i32 {
    match unsafe { is_standard(name) } {
        true => set_standard_metadata(buffer, kind, memory, len),
        false => UNSUPPORTED,
    }
}

#[repr(C)]
struct MetadataKind {
    name: *const c_char,
    value: i64,
    description: *const c_char,
    is_gettable: bool,
    is_settable: bool,
    reserved: [u8; 32],
}

struct MetadataKinds(Vec<MetadataKind>);

unsafe impl Send for MetadataKinds {}
unsafe impl Sync for MetadataKinds {}

extern "C" fn list_metadata(list: *mut *const MetadataKind, count: *mut usize) -> i32 {
    static KINDS: OnceLock<MetadataKinds> = OnceLock::new();
    let kinds = KINDS.get_or_init(|| {
        let kinds = (standard::BUFFER_ID..=standard::STRIDE).map(|value| MetadataKind {
            name: STANDARD.as_ptr(),
            value,
            description: std::ptr::null(),
            is_gettable: true,
            is_settable: matches!(value, standard::DATASPACE..=standard::LAST_HDR),
            reserved: [0; 32],
        });
        MetadataKinds(kinds.collect())
    });
    unsafe {
        list.write(kinds.0.as_ptr());
        count.write(kinds.0.len());
    }
    NONE
}

extern "C" fn dump(_: *const Handle, _: *const c_void, _: *const c_void) -> i32 {
    NONE
}

extern "C" fn dump_all(_: *const c_void, _: *const c_void, _: *const c_void) -> i32 {
    NONE
}

extern "C" fn reserved_region(_: *const Handle, region: *mut *mut c_void, len: *mut u64) -> i32 {
    unsafe {
        region.write(std::ptr::null_mut());
        len.write(0);
    }
    NONE
}
