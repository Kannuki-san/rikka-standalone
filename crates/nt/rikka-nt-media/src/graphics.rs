use std::ops::Range;
use std::sync::Arc;

use rikka_nt_abi::NtStatus;
use rikka_nt_com::{Guid, HResult, Outcome, Scratch};
use rikka_nt_kernel::subsystem::{
    Protect, User, Width, allocate, call_function, library_import, release,
};
use rikka_nt_shared::Mutex;

use crate::keys;
use crate::library::NAME;
use crate::media::{Attributes, CREATE_ALLOCATOR, Held, Sample, Value};

const MANAGER: Guid = Guid::new("eb533d5d-2db6-40f8-97a9-494692014f07");
const CLOSE_DEVICE: usize = 3;
const LOCK_DEVICE: usize = 5;
const OPEN_DEVICE: usize = 6;
const UNLOCK_DEVICE: usize = 9;

const ALLOCATOR: Guid = Guid::new("545b3a48-3283-4f62-866f-a62d8f598f9f");
const SET_MANAGER: usize = 3;
const ALLOCATE_SAMPLE: usize = 6;
const INITIALIZE: usize = 7;

const GRAPHICS_BUFFER: Guid = Guid::new("e7174cfa-1c9e-48b1-8866-626226bfc258");
const GET_RESOURCE: usize = 3;
const GET_SUBRESOURCE: usize = 4;

const DEVICE: Guid = Guid::new("db6f6ddb-ac77-4e88-8253-819df9bbf140");
const GET_CONTEXT: usize = 40;
const RESOURCE: Guid = Guid::new("dc8e63f3-d12b-4952-b47b-5e45026a862d");
const UPDATE: usize = 48;

const OTHER_DEVICE: HResult = HResult(0x8004_1001);

#[derive(Debug)]
struct Pool {
    allocator: Held,
    of: Arc<Attributes>,
}

#[derive(Debug, Default)]
struct Canvas(Range<usize>);

impl Canvas {
    fn with_room(self, len: usize) -> Result<Self, NtStatus> {
        if self.0.len() >= len {
            return Ok(self);
        }
        drop(self);
        allocate(len, Protect::READ_WRITE).map(Self)
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        if !self.0.is_empty()
            && let Err(status) = release(self.0.start)
        {
            tracing::debug!(%status, "failed to free memory of pictures");
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Lines {
    pub(crate) stride: usize,
    pub(crate) len: usize,
}

#[derive(Debug)]
pub(crate) struct Graphics {
    manager: Held,
    handle: Mutex<Option<u64>>,
    pool: Mutex<Option<Arc<Pool>>>,
    canvas: Mutex<Canvas>,
}

impl Graphics {
    pub(crate) fn new(manager: &Held) -> Outcome<Self> {
        Ok(Self {
            manager: manager.query(&MANAGER)?,
            handle: Mutex::new(None),
            pool: Mutex::new(None),
            canvas: Mutex::default(),
        })
    }

    fn handle(&self) -> Outcome<u64> {
        if let Some(handle) = *self.handle.lock() {
            return Ok(handle);
        }
        let scratch = Scratch::new()?;
        let at = scratch.put(&[0; 8])?;
        self.manager.call(OPEN_DEVICE, &[at])?;
        let handle = Width::of_process().read(at)?;
        *self.handle.lock() = Some(handle);
        Ok(handle)
    }

    fn close(&self) {
        let handle = self.handle.lock().take();
        if let Some(handle) = handle
            && let Err(error) = self.manager.call(CLOSE_DEVICE, &[handle])
        {
            tracing::debug!(?error, "failed to close a device");
        }
    }

    fn with_device<R>(&self, work: impl FnOnce(&Held) -> Outcome<R>) -> Outcome<R> {
        const WAITS: u64 = 1;
        const KEEPS_NOTHING: u64 = 0;
        let lock = || {
            let handle = self.handle()?;
            let scratch = Scratch::new()?;
            let id = scratch.put(&DEVICE.0)?;
            let device = self
                .manager
                .get_with(LOCK_DEVICE, |to| vec![handle, id, to, WAITS])?;
            Ok((handle, device))
        };
        let (handle, device) = match lock() {
            Err(OTHER_DEVICE) => {
                self.close();
                let gone = self.pool.lock().take();
                drop(gone);
                lock()?
            }
            locked => locked?,
        };
        let done = work(&device);
        drop(device);
        self.manager.call(UNLOCK_DEVICE, &[handle, KEEPS_NOTHING])?;
        done
    }

    fn new_pool(&self, picture: &Attributes, wishes: Option<&Attributes>) -> Outcome<Held> {
        const LEAST_SAMPLES: u32 = 3;
        const MOST_SAMPLES: u64 = 64;
        const USES: u32 = 0x8 | 0x200;
        let create = library_import(NAME, CREATE_ALLOCATOR).ok_or(HResult::FAILED)?;
        let allocator = {
            let scratch = Scratch::new()?;
            let id = scratch.put(&ALLOCATOR.0)?;
            Held::made(|to| Ok(HResult(call_function(create, &[id, to])? as u32)))?
        };
        allocator.call(SET_MANAGER, &[self.manager.address()])?;
        let wish = |key| wishes.and_then(|wishes| wishes.number(key));
        let attributes = Attributes::new()?;
        let uses = USES | wish(&keys::BIND_FLAGS).unwrap_or(0);
        attributes.set(&keys::BIND_FLAGS, &Value::Number(uses))?;
        for key in [&keys::USAGE, &keys::SHARED, &keys::SHARED_WITHOUT_MUTEX] {
            if let Some(value) = wish(key) {
                attributes.set(key, &Value::Number(value))?;
            }
        }
        let count = wish(&keys::LEAST_SAMPLES).unwrap_or(0).max(LEAST_SAMPLES);
        let arguments = [
            count.into(),
            MOST_SAMPLES.max(count.into()),
            attributes.0.address(),
            picture.0.address(),
        ];
        allocator.call(INITIALIZE, &arguments)?;
        Ok(allocator)
    }

    pub(crate) fn sample(
        &self,
        chosen: &Arc<Attributes>,
        picture: impl FnOnce() -> Outcome<Attributes>,
        wishes: Option<&Attributes>,
    ) -> Outcome<Sample> {
        let known = self.pool.lock().clone();
        let known = known.filter(|pool| Arc::ptr_eq(&pool.of, chosen));
        let pool = match known {
            Some(pool) => pool,
            None => {
                let pool = Arc::new(Pool {
                    allocator: self.new_pool(&picture()?, wishes)?,
                    of: chosen.clone(),
                });
                let before = self.pool.lock().replace(pool.clone());
                drop(before);
                pool
            }
        };
        let sample = pool.allocator.get(ALLOCATE_SAMPLE)?;
        Ok(Sample(Attributes(sample)))
    }

    pub(crate) fn upload(
        &self,
        sample: &Sample,
        lines: Lines,
        paint: impl FnOnce(User<u8>) -> Result<(), NtStatus>,
    ) -> Outcome {
        const EVERYTHING: u64 = 0;
        let memory = sample.memory()?;
        let picture = memory.object().query(&GRAPHICS_BUFFER)?;
        let scratch = Scratch::new()?;
        let id = scratch.put(&RESOURCE.0)?;
        let resource = picture.get_with(GET_RESOURCE, |to| vec![id, to])?;
        let index = scratch.slot::<u32>(8);
        picture.call(GET_SUBRESOURCE, &[index.address()])?;
        let index = index.read()?;

        let before = std::mem::take(&mut *self.canvas.lock());
        let canvas = before.with_room(lines.len)?;
        let at = canvas.0.start as u64;
        paint(User::new(at))?;
        let done = self.with_device(|device| {
            let context = Held::made(|to| {
                device.tell(GET_CONTEXT, &[to])?;
                Ok(HResult::OK)
            })?;
            let [stride, len] = [lines.stride, lines.len].map(|count| count as u64);
            let place = [resource.address(), index.into(), EVERYTHING];
            context.tell(UPDATE, &[&place[..], &[at, stride, len]].concat())
        });
        *self.canvas.lock() = canvas;
        done?;
        memory.set_len(lines.len)
    }
}

impl Drop for Graphics {
    fn drop(&mut self) {
        self.close();
    }
}
