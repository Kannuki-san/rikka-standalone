use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};

use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{
    DriverFunction, Long, Protect, User, allocate, allocate_static, release,
};
use rikka_sync::Mutex;

use crate::egl::display;

macro_rules! host {
    ($name:literal, fn($($argument:ty),*) $(-> $answer:ty)?) => {
        display()
            .and_then(|display| display.address_of($name))
            .map(|address| unsafe {
                std::mem::transmute::<
                    *const (),
                    unsafe extern "C" fn($($argument),*) $(-> $answer)?,
                >(address)
            })
    };
}

pub(crate) fn commands() -> Vec<DriverFunction> {
    let commands = function_table! {
        glGetString => text,
        glGetStringi => indexed_text,
        glShaderSource => shader_source,
        glShaderSourceARB => shader_source,
        glCreateShaderProgramv => create_program,
        glTransformFeedbackVaryings => feedback_names,
        glTransformFeedbackVaryingsEXT => feedback_names,
        glGetUniformIndices => uniform_indices,
        glMultiDrawElements => draw_many,
        glMultiDrawElementsEXT => draw_many,
        glMultiDrawElementsBaseVertex => draw_many_from,
        glBindVertexBuffers => bind_vertex_buffers,
        glBindBuffersRange => bind_buffer_ranges,
        glGetPointerv => pointer,
        glGetVertexAttribPointerv => attribute_pointer,
        glGetBufferPointerv => mapped_pointer,
        glFenceSync => fence,
        glIsSync => is_fence,
        glDeleteSync => delete_fence,
        glClientWaitSync => wait_for_fence,
        glWaitSync => wait_on_server,
        glGetSynciv => fence_state,
        glMapBuffer => map,
        glMapBufferARB => map,
        glMapBufferRange => map_range,
        glUnmapBuffer => unmap,
        glUnmapBufferARB => unmap,
        glMapNamedBuffer => map_named,
        glMapNamedBufferRange => map_named_range,
        glUnmapNamedBuffer => unmap_named,
        glFlushMappedBufferRange => flush_mapped,
        glDebugMessageCallback => no_listener,
        glDebugMessageCallbackARB => no_listener,
        glDebugMessageCallbackKHR => no_listener,
    };
    commands.to_vec()
}

unsafe fn low_text(text: *const c_char) -> u32 {
    static COPIES: Mutex<Option<HashMap<Vec<u8>, u32>>> = Mutex::new(None);
    if text.is_null() {
        return 0;
    }
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes_with_nul();
    let mut copies = COPIES.lock();
    let copies = copies.get_or_insert_default();
    if let Some(copy) = copies.get(bytes) {
        return *copy;
    }
    let mut words = vec![0; bytes.len().div_ceil(size_of::<u64>())];
    for (word, chunk) in words.iter_mut().zip(bytes.chunks(size_of::<u64>())) {
        let mut whole = [0; size_of::<u64>()];
        whole[..chunk.len()].copy_from_slice(chunk);
        *word = u64::from_le_bytes(whole);
    }
    let copy = allocate_static(&words).unwrap_or_default() as u32;
    copies.insert(bytes.to_vec(), copy);
    copy
}

pub(crate) fn text_at(text: &CStr) -> u64 {
    unsafe { low_text(text.as_ptr()) }.into()
}

fn text(name: u32) -> u32 {
    let get = host!("glGetString", fn(u32) -> *const c_char);
    get.map_or(0, |get| unsafe { low_text(get(name)) })
}

fn indexed_text(name: u32, index: u32) -> u32 {
    let get = host!("glGetStringi", fn(u32, u32) -> *const c_char);
    get.map_or(0, |get| unsafe { low_text(get(name, index)) })
}

fn widened(array: User<u32>, count: i32) -> Vec<u64> {
    let read = array
        .given()
        .and_then(|array| array.read_all(count.max(0) as usize).ok());
    read.unwrap_or_default()
        .into_iter()
        .map(u64::from)
        .collect()
}

fn shader_source(shader: u32, count: i32, texts: User<u32>, lens: u64) {
    if let Some(set) = host!("glShaderSource", fn(u32, i32, *const u64, u64)) {
        unsafe { set(shader, count, widened(texts, count).as_ptr(), lens) };
    }
}

fn create_program(kind: u32, count: i32, texts: User<u32>) -> u32 {
    let make = host!("glCreateShaderProgramv", fn(u32, i32, *const u64) -> u32);
    make.map_or(0, |make| unsafe {
        make(kind, count, widened(texts, count).as_ptr())
    })
}

fn feedback_names(program: u32, count: i32, names: User<u32>, mode: u32) {
    if let Some(set) = host!("glTransformFeedbackVaryings", fn(u32, i32, *const u64, u32)) {
        unsafe { set(program, count, widened(names, count).as_ptr(), mode) };
    }
}

fn uniform_indices(program: u32, count: i32, names: User<u32>, to: u64) {
    if let Some(get) = host!("glGetUniformIndices", fn(u32, i32, *const u64, u64)) {
        unsafe { get(program, count, widened(names, count).as_ptr(), to) };
    }
}

fn draw_many(mode: u32, counts: u64, kind: u32, indices: User<u32>, count: i32) {
    if let Some(draw) = host!("glMultiDrawElements", fn(u32, u64, u32, *const u64, i32)) {
        unsafe { draw(mode, counts, kind, widened(indices, count).as_ptr(), count) };
    }
}

fn draw_many_from(mode: u32, counts: u64, kind: u32, indices: User<u32>, count: i32, bases: u64) {
    let draw = host!(
        "glMultiDrawElementsBaseVertex",
        fn(u32, u64, u32, *const u64, i32, u64)
    );
    if let Some(draw) = draw {
        let indices = widened(indices, count);
        unsafe { draw(mode, counts, kind, indices.as_ptr(), count, bases) };
    }
}

fn or_none(array: &[u64]) -> *const u64 {
    if array.is_empty() {
        std::ptr::null()
    } else {
        array.as_ptr()
    }
}

fn bind_vertex_buffers(first: u32, count: i32, buffers: u64, offsets: User<u32>, strides: u64) {
    if let Some(bind) = host!("glBindVertexBuffers", fn(u32, i32, u64, *const u64, u64)) {
        let offsets = widened(offsets, count);
        unsafe { bind(first, count, buffers, or_none(&offsets), strides) };
    }
}

fn bind_buffer_ranges(
    target: u32,
    first: u32,
    count: i32,
    buffers: u64,
    offsets: User<u32>,
    sizes: User<u32>,
) {
    let bind = host!(
        "glBindBuffersRange",
        fn(u32, u32, i32, u64, *const u64, *const u64)
    );
    if let Some(bind) = bind {
        let (offsets, sizes) = (widened(offsets, count), widened(sizes, count));
        let (offsets, sizes) = (or_none(&offsets), or_none(&sizes));
        unsafe { bind(target, first, count, buffers, offsets, sizes) };
    }
}

fn give(to: User<u32>, address: u64) {
    if to.write(address as u32).is_err() {
        tracing::debug!("program gave no room for an address");
    }
}

fn pointer(name: u32, to: User<u32>) {
    let mut found = 0;
    if let Some(get) = host!("glGetPointerv", fn(u32, *mut u64)) {
        unsafe { get(name, &raw mut found) };
    }
    give(to, found);
}

fn attribute_pointer(index: u32, name: u32, to: User<u32>) {
    let mut found = 0;
    if let Some(get) = host!("glGetVertexAttribPointerv", fn(u32, u32, *mut u64)) {
        unsafe { get(index, name, &raw mut found) };
    }
    give(to, found);
}

static FENCES: Mutex<Option<(HashMap<u32, usize>, u32)>> = Mutex::new(None);

fn fence_of(number: u32) -> *mut c_void {
    let fences = FENCES.lock();
    let found = fences.as_ref().and_then(|(known, _)| known.get(&number));
    found.map_or(std::ptr::null_mut(), |fence| *fence as *mut c_void)
}

fn fence(condition: u32, flags: u32) -> u32 {
    let Some(make) = host!("glFenceSync", fn(u32, u32) -> *mut c_void) else {
        return 0;
    };
    let made = unsafe { make(condition, flags) };
    if made.is_null() {
        return 0;
    }
    let mut fences = FENCES.lock();
    let (known, last) = fences.get_or_insert_default();
    *last += 1;
    known.insert(*last, made as usize);
    *last
}

fn is_fence(number: u32) -> u32 {
    (!fence_of(number).is_null()).into()
}

fn delete_fence(number: u32) {
    let fence = fence_of(number);
    if let Some((known, _)) = FENCES.lock().as_mut() {
        known.remove(&number);
    }
    if let Some(delete) = host!("glDeleteSync", fn(*mut c_void)) {
        unsafe { delete(fence) };
    }
}

fn wait_for_fence(number: u32, flags: u32, Long(timeout): Long) -> u32 {
    const FAILED: u32 = 0x911d;
    let wait = host!("glClientWaitSync", fn(*mut c_void, u32, u64) -> u32);
    wait.map_or(FAILED, |wait| unsafe {
        wait(fence_of(number), flags, timeout)
    })
}

fn wait_on_server(number: u32, flags: u32, Long(timeout): Long) {
    if let Some(wait) = host!("glWaitSync", fn(*mut c_void, u32, u64)) {
        unsafe { wait(fence_of(number), flags, timeout) };
    }
}

fn fence_state(number: u32, name: u32, room: i32, len: u64, to: u64) {
    if let Some(get) = host!("glGetSynciv", fn(*mut c_void, u32, i32, u64, u64)) {
        unsafe { get(fence_of(number), name, room, len, to) };
    }
}

#[derive(Clone, Copy, Debug)]
struct Mapping {
    copy: usize,
    offset: u64,
    len: u64,
    access: u32,
}

static MAPPINGS: Mutex<Option<HashMap<u32, Mapping>>> = Mutex::new(None);

const READS: u32 = 1 << 0;
const WRITES: u32 = 1 << 1;
const FLUSHES_ITSELF: u32 = 1 << 4;
const REPLACES_RANGE: u32 = 1 << 2;
const REPLACES_ALL: u32 = 1 << 3;

fn bound_to(target: u32) -> u32 {
    let query = match target {
        0x8892 => 0x8894,
        0x8893 => 0x8895,
        0x88eb => 0x88ed,
        0x88ec => 0x88ef,
        0x8a11 => 0x8a28,
        0x8c2a => 0x8c2a,
        0x8c8e => 0x8c8f,
        0x8f36 | 0x8f37 => target,
        0x8f3f => 0x8f43,
        0x90d2 => 0x90d3,
        0x90ee => 0x90ef,
        0x9192 => 0x9193,
        0x92c0 => 0x92c1,
        _ => return 0,
    };
    let mut buffer = 0;
    if let Some(get) = host!("glGetIntegerv", fn(u32, *mut u32)) {
        unsafe { get(query, &raw mut buffer) };
    }
    buffer
}

fn len_of(buffer: u32) -> u64 {
    const BUFFER_SIZE: u32 = 0x8764;
    let mut len = 0;
    if let Some(get) = host!("glGetNamedBufferParameteri64v", fn(u32, u32, *mut u64)) {
        unsafe { get(buffer, BUFFER_SIZE, &raw mut len) };
    }
    len
}

fn map_named_range(buffer: u32, offset: u32, len: u32, access: u32) -> u32 {
    let (offset, len) = (u64::from(offset), u64::from(len));
    let Ok(memory) = allocate((len as usize).max(1), Protect::READ_WRITE) else {
        return 0;
    };
    let is_replaced = access & (REPLACES_RANGE | REPLACES_ALL) != 0 && access & READS == 0;
    if !is_replaced && let Some(get) = host!("glGetNamedBufferSubData", fn(u32, u64, u64, u64)) {
        unsafe { get(buffer, offset, len, memory.start as u64) };
    }
    let mapping = Mapping {
        copy: memory.start,
        offset,
        len,
        access,
    };
    MAPPINGS
        .lock()
        .get_or_insert_default()
        .insert(buffer, mapping);
    memory.start as u32
}

fn map_named(buffer: u32, access: u32) -> u32 {
    const READ_ONLY: u32 = 0x88b8;
    const WRITE_ONLY: u32 = 0x88b9;
    let access = match access {
        READ_ONLY => READS,
        WRITE_ONLY => WRITES,
        _ => READS | WRITES,
    };
    map_named_range(buffer, 0, len_of(buffer) as u32, access)
}

fn map(target: u32, access: u32) -> u32 {
    map_named(bound_to(target), access)
}

fn map_range(target: u32, offset: u32, len: u32, access: u32) -> u32 {
    map_named_range(bound_to(target), offset, len, access)
}

fn give_back(buffer: u32, mapping: &Mapping, start: u64, len: u64) {
    if let Some(set) = host!("glNamedBufferSubData", fn(u32, u64, u64, u64)) {
        let from = mapping.copy as u64 + start;
        unsafe { set(buffer, mapping.offset + start, len, from) };
    }
}

fn unmap_named(buffer: u32) -> u32 {
    let gone = MAPPINGS
        .lock()
        .as_mut()
        .and_then(|mappings| mappings.remove(&buffer));
    let Some(mapping) = gone else {
        return 0;
    };
    if mapping.access & WRITES != 0 && mapping.access & FLUSHES_ITSELF == 0 {
        give_back(buffer, &mapping, 0, mapping.len);
    }
    if let Err(status) = release(mapping.copy) {
        tracing::warn!(%status, "failed to free copy of buffer");
    }
    1
}

fn unmap(target: u32) -> u32 {
    unmap_named(bound_to(target))
}

fn mapping_of(target: u32) -> Option<(u32, Mapping)> {
    let buffer = bound_to(target);
    let mapping = *MAPPINGS.lock().as_ref()?.get(&buffer)?;
    Some((buffer, mapping))
}

fn flush_mapped(target: u32, start: u32, len: u32) {
    if let Some((buffer, mapping)) = mapping_of(target) {
        give_back(buffer, &mapping, start.into(), len.into());
    }
}

fn mapped_pointer(target: u32, _name: u32, to: User<u32>) {
    give(
        to,
        mapping_of(target).map_or(0, |(_, mapping)| mapping.copy as u64),
    );
}

fn no_listener(_routine: u32, _argument: u32) {}
