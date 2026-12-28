use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::Argument as _;
use rikka_sync::Mutex;

use super::calls::{Owner, make};
use crate::allocation;
use crate::driver::fields::{Address, Request, requests};
use crate::driver::immediate::context::Context;
use crate::driver::immediate::following::Following;
use crate::driver::immediate::resource::{
    CreateResource, IS_SHARED, LevelSize, Resource, dimension, usage,
};
use crate::driver::sharing::{Allocator, Description};
use crate::driver::slot::Slot;
use crate::fences::Fence;
use crate::gpu::{Device, Error};
use crate::schedule::Engine;
use crate::shared::Order;

requests! {
    OpenResource {
        count: u32,
        allocations: Address,
        resource: u32,
        driver_data: Address,
        driver_data_len: u32,
    }
    HandOn {
        device: Address,
    }
}

fn describe(asked: &CreateResource, size: LevelSize) -> Description {
    Description {
        dimension: asked.dimension,
        usage: asked.usage,
        bind: asked.bind,
        map: asked.map,
        misc: asked.misc,
        format: asked.format,
        samples: asked.samples,
        sample_quality: asked.sample_quality,
        level_count: asked.level_count,
        layer_count: asked.layer_count,
        width: size.width,
        height: size.height,
        depth: size.depth,
    }
}

pub(in crate::driver) fn described(description: Description) -> (CreateResource, LevelSize) {
    let Description {
        width,
        height,
        depth,
        ..
    } = description;
    let asked = CreateResource {
        levels: Address(0),
        contents: Address(0),
        dimension: description.dimension,
        usage: description.usage,
        bind: description.bind,
        map: description.map,
        misc: description.misc,
        format: description.format,
        samples: description.samples,
        sample_quality: description.sample_quality,
        level_count: description.level_count,
        layer_count: description.layer_count,
        primary: Address(0),
        stride: 0,
    };
    let size = LevelSize {
        width,
        height,
        depth,
        physical: [width, height, depth],
    };
    (asked, size)
}

#[derive(Debug)]
pub(super) struct Sharing {
    allocator: Allocator,
    shared: Mutex<Vec<(u32, u64)>>,
    count: AtomicUsize,
    has_fences: AtomicBool,
}

impl Sharing {
    pub(super) fn new(device: u64, kernel: u64) -> Result<Self, NtStatus> {
        Ok(Self {
            allocator: Allocator::new(device, kernel, 0)?,
            shared: Mutex::default(),
            count: AtomicUsize::new(0),
            has_fences: AtomicBool::new(false),
        })
    }

    pub(super) fn concerns(asked: &CreateResource) -> bool {
        asked.misc & IS_SHARED != 0
            && asked.usage != usage::STAGING
            && !matches!(asked.dimension, dimension::BUFFER | dimension::RAW_BUFFER)
    }

    pub(super) fn is_used(&self) -> bool {
        self.count.load(Ordering::Relaxed) != 0
    }

    pub(super) fn has_fences(&self) -> bool {
        self.has_fences.load(Ordering::Relaxed)
    }

    fn note(&self, resource: &Resource, runtime: u64) {
        let mut shared = self.shared.lock();
        shared.push((resource.number, runtime));
        self.count.store(shared.len(), Ordering::Relaxed);
    }

    pub(super) fn create(
        &self,
        device: &'static Device,
        asked: &CreateResource,
        size: LevelSize,
        runtime: u64,
    ) -> Result<Resource, Error> {
        let number = self.allocator.tell(&describe(asked, size), runtime)?;
        let made = || -> Result<Resource, Error> {
            let (mut resource, backing) = Resource::exported(device, asked, size)?;
            resource.number = number;
            if let Some(memory) = allocation::memory(number) {
                let (timeline, signal) = device.exported_timeline(0)?;
                memory.provide(backing, Some(Order::new(signal)));
                resource.following = Some(Following::new(&memory, timeline));
            }
            Ok(resource)
        };
        let resource = made().inspect_err(|_| self.allocator.forget(runtime))?;
        self.note(&resource, runtime);
        Ok(resource)
    }

    pub(super) fn forget(&self, resource: &Resource) {
        let runtime = {
            let mut shared = self.shared.lock();
            let at = shared
                .iter()
                .position(|(number, _)| *number == resource.number);
            let Some(at) = at else {
                return;
            };
            let (_, runtime) = shared.swap_remove(at);
            self.count.store(shared.len(), Ordering::Relaxed);
            runtime
        };
        self.allocator.forget(runtime);
    }
}

pub(super) fn open_resource(
    owner: Owner,
    request: Request<OpenResource>,
    slot: Slot<Resource>,
    runtime: u64,
) {
    make(owner, slot, |device| {
        let given = request.read()?;
        let description = Description::read(given.driver_data.0, given.driver_data_len)?;
        let (asked, size) = described(description);
        let memory = allocation::memory(given.resource).ok_or(NtStatus::INVALID_HANDLE)?;
        let backing = memory.backing().ok_or(NtStatus::INVALID_HANDLE)?;
        let mut resource = Resource::imported(device, &asked, size, backing)?;
        resource.number = given.resource;
        resource.following = Following::join(device, &memory)?;
        if let Some(state) = owner.get() {
            state.sharing.note(&resource, runtime);
        }
        Ok(resource)
    });
    if let (Some(state), Some(resource)) = (owner.get(), slot.get()) {
        state.recorder.post(|context| {
            context.follow(resource);
            Ok(())
        });
    }
}

pub(super) fn hand_on(request: Request<HandOn>) -> u32 {
    let state = request
        .read()
        .ok()
        .and_then(|asked| Owner::from_raw(asked.device.0).get());
    if let Some(state) = state {
        state.hand_over_all();
    }
    0
}

pub(super) struct Turn(pub(super) Owner);

impl Turn {
    fn post<W>(&self, work: W)
    where
        W: FnOnce(&mut Context) -> Result<(), Error> + Send + 'static,
    {
        if let Some(state) = self.0.get() {
            state.sharing.has_fences.store(true, Ordering::Relaxed);
            state.settle();
            state.recorder.post(work);
            state.recorder.hand_over();
        }
    }
}

impl Engine for Turn {
    fn signal(&self, fence: Arc<Fence>, value: u64) {
        self.post(move |context| context.signal(&fence, value));
    }

    fn wait(&self, fence: Arc<Fence>, value: u64) {
        self.post(move |context| context.wait(&fence, value));
    }
}
