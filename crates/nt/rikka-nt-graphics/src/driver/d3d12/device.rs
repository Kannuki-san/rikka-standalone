use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{Argument as _, User, call_function};
use rikka_sync::Mutex;

use super::queue::CommandQueue;
use crate::driver::result;
use crate::driver::sharing::Allocator;
use crate::driver::slot::{SLOT_LEN, Slot};
use crate::gpu::Device;
use crate::kmt::structures;

structures! {
    CreateDevice {
        runtime: u64,
        interface: u32,
        version: u32,
        kernel_callbacks: u64,
        device: u64,
        callbacks: u64,
        flags: u32,
        padding: u32,
        reserved_ranges: u64,
        reserved_range_count: u32,
        end: u32,
    }
}

structures! {
    Callbacks {
        set_error: u64,
        set_list_error: u64,
        set_list_table: u64,
        create_context: u64,
        create_virtual_context: u64,
        destroy_context: u64,
    }
    CreateContext {
        node: u32,
        engines: u32,
        flags: u32,
        padding: u32,
        private: u64,
        private_len: u32,
        more_padding: u32,
        context: u64,
    }
}

#[derive(Debug)]
pub(super) struct DeviceState {
    pub(super) gpu: &'static Device,
    pub(super) allocator: Allocator,
    queues: Mutex<Vec<&'static CommandQueue>>,
    callbacks: Callbacks,
}

pub(super) type Owner = Slot<DeviceState>;

impl DeviceState {
    pub(super) fn name_table(&self, list: u64, queue_flags: u32) -> Result<(), NtStatus> {
        call_function(
            self.callbacks.set_list_table,
            &[list, super::adapter::list_table(queue_flags)],
        )
        .map(drop)
    }

    pub(super) fn open_context(&self, queue: u64) -> Result<(u64, u32), NtStatus> {
        let mut request = CreateContext {
            node: 0,
            engines: 1,
            flags: 0,
            padding: 0,
            private: 0,
            private_len: 0,
            more_padding: 0,
            context: 0,
        };
        let at = std::ptr::from_mut(&mut request);
        let create = self.callbacks.create_virtual_context;
        let answer = call_function(create, &[queue, at as u64])? as u32;
        if answer != result::OK {
            tracing::warn!(answer = format_args!("{answer:#x}"), "no context");
        }
        let context = unsafe { at.read_volatile() }.context;
        Ok((context, crate::schedule::opened()))
    }

    pub(super) fn close_context(&self, queue: u64, context: u64) {
        let request = std::ptr::from_ref(&context) as u64;
        if let Err(status) = call_function(self.callbacks.destroy_context, &[queue, request]) {
            tracing::warn!(%status, "failed to close context");
        }
    }

    pub(super) fn add_queue(&self, queue: Option<&'static CommandQueue>) {
        self.queues.lock().extend(queue);
    }

    pub(super) fn remove_queue(&self, queue: &CommandQueue) {
        self.queues
            .lock()
            .retain(|known| !std::ptr::eq(*known, queue));
    }
}

pub(super) fn size(_adapter: u64, _request: u64) -> u64 {
    SLOT_LEN
}

pub(super) fn create(_adapter: u64, request: User<CreateDevice>) -> u32 {
    const ALLOCATE: usize = 12;
    let done = || {
        let asked = request.read()?;
        let gpu = Device::current().ok_or(NtStatus::NOT_FOUND)?;
        let state = DeviceState {
            gpu,
            allocator: Allocator::new(asked.runtime, asked.callbacks, ALLOCATE)?,
            queues: Mutex::default(),
            callbacks: User::new(asked.callbacks).read()?,
        };
        Owner::from_raw(asked.device).put(Some(Box::new(state)))
    };
    result::of(done())
}

pub(super) fn destroy(owner: Owner) {
    owner.take();
}

pub(super) fn object_size(_owner: u64, _request: u64) -> u64 {
    SLOT_LEN
}

const VIDEO: u32 = 2;

fn tell_one(value: Option<u32>, count: User<u32>, to: User<u32>) -> u32 {
    let told = || {
        if let (Some(value), Some(to)) = (value, to.given()) {
            to.write(value)?;
        }
        count.write(value.is_some().into())
    };
    result::of(told())
}

pub(super) fn features(_owner: Owner, highest: u32, count: User<u32>, to: User<u32>) -> u32 {
    tell_one((highest >= VIDEO).then_some(VIDEO), count, to)
}

pub(super) fn feature_versions(
    _owner: Owner,
    feature: u32,
    count: User<u32>,
    to: User<u32>,
) -> u32 {
    const VERSION: u32 = 25;
    tell_one((feature == VIDEO).then_some(VERSION), count, to)
}

pub(super) fn enable_feature(_owner: Owner, feature: u32, version: u32) -> u32 {
    tracing::debug!(feature, version, "feature enabled");
    result::OK
}

pub(super) fn set_feature_callbacks(_owner: Owner, _table: u32, _callbacks: u64, _len: u64) -> u32 {
    result::OK
}

pub(super) fn format_support(owner: Owner, format: u32, to: User<u32>) {
    if let Some(state) = owner.get() {
        let _ = to.write(state.gpu.gpu.format_support(format));
    }
}

pub(super) fn sample_quality(owner: Owner, format: u32, samples: u32, _flags: u32, to: User<u32>) {
    if let Some(state) = owner.get() {
        let is_supported = state.gpu.gpu.takes_samples(format, samples);
        let _ = to.write(u32::from(is_supported));
    }
}

pub(super) fn node_map(_owner: Owner, count: u32, to: User<u32>) {
    for index in 0..count as usize {
        let _ = to.at(index).write(index as u32);
    }
}

pub(super) fn node_mask(_owner: Owner) -> u32 {
    1
}

pub(super) fn make_resident(_owner: Owner, _request: u64) -> u32 {
    result::OK
}

pub(super) fn evict(_owner: Owner, _request: u64) -> u32 {
    result::OK
}

pub(super) fn nothing_private(_owner: Owner, _request: u64) -> u32 {
    0
}
