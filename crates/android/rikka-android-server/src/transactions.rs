use std::os::fd::OwnedFd;

use rikka_android_binder::{Binder, Error, Reader, Result};

const GRAPHIC_BUFFER: u32 = u32::from_be_bytes(*b"GB01");
const BUFFER_HEADER_LEN: usize = 13 * 4;

/// Memory of the graphics processor that an app has drawn into.
#[derive(Debug)]
pub(crate) struct GraphicBuffer {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: i32,
    pub(crate) identity: u64,
    /// What our own allocator noted about it.
    pub(crate) numbers: Vec<i32>,
    pub(crate) files: Vec<OwnedFd>,
}

/// A buffer an app hands over to be shown.
#[derive(Debug)]
pub(crate) struct Buffer {
    /// Missing if it was sent before under the same key.
    pub(crate) graphic: Option<GraphicBuffer>,
    /// Signals once the app has finished drawing.
    pub(crate) acquire_fence: Option<OwnedFd>,
    pub(crate) frame: u64,
    pub(crate) release_listener: Option<Binder>,
    /// Who remembers the buffer, and under which number.
    pub(crate) key: (Option<Binder>, u64),
    pub(crate) producer: u32,
}

/// Who wants to hear that a change has reached the screen.
#[derive(Clone, Debug)]
pub(crate) struct Listener {
    pub(crate) listener: Option<Binder>,
    pub(crate) callbacks: Vec<(i64, i32)>,
}

/// What is to change about a layer.
#[derive(Debug, Default)]
pub(crate) struct Change {
    pub(crate) surface: Option<Binder>,
    pub(crate) position: Option<(f32, f32)>,
    pub(crate) z: Option<i32>,
    pub(crate) relative_to: Option<Option<Binder>>,
    pub(crate) parent: Option<Option<Binder>>,
    pub(crate) scale: Option<[f32; 2]>,
    pub(crate) crop: Option<[f32; 4]>,
    pub(crate) alpha: Option<f32>,
    pub(crate) color: Option<[f32; 3]>,
    pub(crate) flags: Option<(u32, u32)>,
    pub(crate) transform: Option<u32>,
    pub(crate) destination: Option<[i32; 4]>,
    pub(crate) buffer: Option<Option<Buffer>>,
    pub(crate) release_channel: Option<OwnedFd>,
    pub(crate) listeners: Vec<Listener>,
}

/// Changes of layers that appear on the screen at once.
#[derive(Debug)]
pub(crate) struct Transaction {
    pub(crate) identity: u64,
    pub(crate) forgotten: Vec<(Option<Binder>, u64)>,
    pub(crate) listeners: Vec<Listener>,
    pub(crate) changes: Vec<Change>,
}

/// The bits that say what a change is about.
#[derive(Clone, Copy)]
struct What([u64; 2]);

impl What {
    const POSITION: usize = 0;
    const LAYER: usize = 1;
    const ALPHA: usize = 3;
    const MATRIX: usize = 4;
    const FLAGS: usize = 6;
    const RELATIVE_LAYER: usize = 14;
    const REPARENT: usize = 15;
    const COLOR: usize = 16;
    const BUFFER_TRANSFORM: usize = 18;
    const CROP: usize = 20;
    const BUFFER: usize = 21;
    const DESTINATION: usize = 32;

    fn has(self, bit: usize) -> bool {
        self.0[bit / 64] >> (bit % 64) & 1 != 0
    }
}

fn floats<const COUNT: usize>(data: &mut Reader) -> Result<[f32; COUNT]> {
    let mut values = [0.0; COUNT];
    for value in &mut values {
        *value = data.f32()?;
    }
    Ok(values)
}

/// Skips bytes that stand behind their length.
fn skip_flat(data: &mut Reader) -> Result<()> {
    let len = data.len()?.unwrap_or(0);
    data.raw(len).map(|_| ())
}

fn rectangle(data: &mut Reader) -> Result<[i32; 4]> {
    Ok([data.i32()?, data.i32()?, data.i32()?, data.i32()?])
}

/// Skips an object that stands behind a mark and its length.
fn skip_sized(data: &mut Reader) -> Result<()> {
    data.optional(|data| data.sized(|_, _| Ok(()))).map(|_| ())
}

/// Reads an object that brings files along: its bytes and the files.
fn with_files<T>(
    data: &mut Reader,
    read: impl FnOnce(&[u8]) -> Option<T>,
) -> Result<(T, Vec<OwnedFd>)> {
    let len = data.len()?.ok_or(Error::Parcel)?;
    let count = data.len()?.ok_or(Error::Parcel)?;
    let value = read(data.raw(len)?).ok_or(Error::Parcel)?;
    let files = (0..count).map(|_| data.file()).collect::<Result<_>>()?;
    Ok((value, files))
}

pub(crate) fn fence(data: &mut Reader) -> Result<Option<OwnedFd>> {
    let ((), files) = with_files(data, |_| Some(()))?;
    Ok(files.into_iter().next())
}

fn listener(data: &mut Reader) -> Result<Listener> {
    let listener = data.binder()?;
    let callbacks = data.list(|data| {
        let _is_there = data.bool()?;
        Ok((data.i64()?, data.i32()?))
    })?;
    Ok(Listener {
        listener,
        callbacks,
    })
}

fn surface_control(data: &mut Reader) -> Result<Option<Binder>> {
    if !data.bool()? {
        return Ok(None);
    }
    let _client = data.binder()?;
    let handle = data.binder()?;
    let _layer = data.i32()?;
    let _name = data.optional_string()?;
    for _ in 0..4 {
        data.i32()?;
    }
    Ok(handle)
}

fn skip_window_info(data: &mut Reader) -> Result<()> {
    if !data.bool()? {
        return Ok(());
    }
    let _token = data.binder()?;
    let _timeout = data.i64()?;
    let _identity = data.i32()?;
    let _name = data.optional_string()?;
    let _flags = data.i32()?;
    let _kind = data.i32()?;
    rectangle(data)?;
    for _ in 0..3 {
        data.i32()?;
    }
    floats::<8>(data)?;
    for _ in 0..3 {
        data.i32()?;
    }
    let _package = data.optional_string()?;
    let _input = data.i32()?;
    let _display = data.i32()?;
    data.sized(|_, _| Ok(()))?;
    skip_flat(data)?;
    let _replaces = data.bool()?;
    for _ in 0..3 {
        data.binder()?;
    }
    let _occludes = data.bool()?;
    if data.bool()? {
        floats::<6>(data)?;
    }
    Ok(())
}

impl GraphicBuffer {
    fn read(data: &mut Reader) -> Result<Self> {
        let word = |bytes: &[u8], index: usize| -> Option<u32> {
            let bytes = bytes.get(index * 4..)?.first_chunk()?;
            Some(u32::from_le_bytes(*bytes))
        };
        let (mut buffer, files) = with_files(data, |bytes| {
            if word(bytes, 0)? != GRAPHIC_BUFFER {
                return None;
            }
            let numbers = bytes.get(BUFFER_HEADER_LEN..)?.chunks_exact(4);
            Some(Self {
                width: word(bytes, 1)?,
                height: word(bytes, 2)?,
                format: word(bytes, 4)? as i32,
                identity: u64::from(word(bytes, 7)?) << 32 | u64::from(word(bytes, 8)?),
                numbers: numbers
                    .map(|number| i32::from_le_bytes([number[0], number[1], number[2], number[3]]))
                    .collect(),
                files: Vec::new(),
            })
        })?;
        buffer.files = files;
        Ok(buffer)
    }
}

impl Buffer {
    fn read(data: &mut Reader) -> Result<Self> {
        let _flags = data.i32()?;
        let graphic = data.optional(GraphicBuffer::read)?;
        let acquire_fence = data.optional(fence)?.flatten();
        let frame = data.u64()?;
        let release_listener = data.binder()?;
        let _endpoint = data.binder()?;
        let key = (data.binder()?, data.u64()?);
        let _has_barrier = data.bool()?;
        let _barrier = data.u64()?;
        let producer = data.u32()?;
        let _dequeued = data.i64()?;
        Ok(Self {
            graphic,
            acquire_fence,
            frame,
            release_listener,
            key,
            producer,
        })
    }
}

impl Change {
    fn read(data: &mut Reader) -> Result<Self> {
        let surface = data.binder()?;
        let _layer = data.i32()?;
        let what = What([data.u64()?, data.u64()?]);
        let position = (data.f32()?, data.f32()?);
        let z = data.i32()?;
        let _stack = data.u32()?;
        let flags = (data.u32()?, data.u32()?);
        let [across, _, _, down] = floats::<4>(data)?;
        let [top, left, bottom, right] = floats::<4>(data)?;
        let relative_to = surface_control(data)?;
        let parent = surface_control(data)?;
        let [red, green, blue, alpha] = floats::<4>(data)?;
        skip_window_info(data)?;
        skip_flat(data)?;
        let transform = data.u32()?;
        let _to_display = data.bool()?;
        let _dataspace = data.u32()?;
        skip_flat(data)?;
        skip_flat(data)?;
        let _api = data.i32()?;
        if data.bool()? {
            return Err(Error::Parcel);
        }
        floats::<16>(data)?;
        for _ in 0..2 {
            data.sized(|_, _| Ok(()))?;
        }
        floats::<4>(data)?;
        let _blur = data.u32()?;
        let _blur_scale = data.f32()?;
        data.optional(|data| {
            data.list(|data| {
                data.u32()?;
                data.bytes()
            })
        })?;
        floats::<4>(data)?;
        let _background_space = data.u32()?;
        let _is_agnostic = data.bool()?;
        let listeners = data.list(listener)?;
        let _shadow = data.f32()?;
        skip_sized(data)?;
        skip_sized(data)?;
        let _priority = data.i32()?;
        let _rate = data.f32()?;
        for _ in 0..9 {
            data.i32()?;
        }
        let blurs = data.u32()?;
        for _ in 0..blurs {
            data.raw(14 * 4)?;
        }
        let _stretch = floats::<10>(data)?;
        skip_sized(data)?;
        let _buffer_crop = rectangle(data)?;
        let destination = rectangle(data)?;
        let _is_trusted = data.i32()?;
        let _drops_input = data.u32()?;
        let buffer = data
            .optional(|data| {
                let _is_there = data.bool()?;
                Buffer::read(data)
            })?;
        skip_sized(data)?;
        data.optional(|data| {
            data.binder()?;
            data.i32()
        })?;
        floats::<3>(data)?;
        let _caching = data.i32()?;
        let release_channel = data
            .optional(|data| {
                let _is_there = data.bool()?;
                let _name = data.optional_string()?;
                data.file()
            })?;
        let _picture_profile = data.i64()?;
        let _content_priority = data.i32()?;
        if data.bool()? {
            return Err(Error::Parcel);
        }
        let _system_priority = data.i32()?;
        let _filter = data.u32()?;
        let _shader = data.binder()?;
        let _target = data.u32()?;
        data.optional(|data| data.bytes())?;
        let is = |bit| what.has(bit);
        Ok(Self {
            surface,
            position: is(What::POSITION).then_some(position),
            z: (is(What::LAYER) || is(What::RELATIVE_LAYER)).then_some(z),
            relative_to: is(What::RELATIVE_LAYER).then_some(relative_to),
            parent: is(What::REPARENT).then_some(parent),
            scale: is(What::MATRIX).then_some([across, down]),
            crop: is(What::CROP).then_some([left, top, right, bottom]),
            alpha: is(What::ALPHA).then_some(alpha),
            color: is(What::COLOR).then_some([red, green, blue]),
            flags: is(What::FLAGS).then_some(flags),
            transform: is(What::BUFFER_TRANSFORM).then_some(transform),
            destination: is(What::DESTINATION).then_some(destination),
            buffer: is(What::BUFFER).then_some(buffer),
            release_channel,
            listeners,
        })
    }
}

impl Transaction {
    pub(crate) fn read(data: &mut Reader) -> Result<Self> {
        let identity = data.u64()?;
        let _flags = data.u32()?;
        let _desired_time = data.i64()?;
        let _is_automatic = data.bool()?;
        skip_sized(data)?;
        let forgotten = data.list(|data| Ok((data.binder()?, data.u64()?)))?;
        data.list(Reader::u64)?;
        let _has_listeners = data.bool()?;
        let listeners = data.list(listener)?;
        data.list(skip_sized)?;
        data.list(Reader::binder)?;
        data.list(|data| data.sized(|_, _| Ok(())))?;
        let changes = data.list(Change::read)?;
        Ok(Self {
            identity,
            forgotten,
            listeners,
            changes,
        })
    }
}
