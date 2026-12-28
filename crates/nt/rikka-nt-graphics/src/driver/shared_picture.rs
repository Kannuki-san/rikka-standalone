use std::sync::{Arc, OnceLock};

use rikka_nt_abi::NtStatus;

use super::d3d11::described;
use super::immediate::context::{Context, Garbage};
use super::immediate::following::Following;
use super::immediate::recorder::Recorder;
use super::immediate::resource::Resource;
use super::immediate::window::{self, Lead, Picture, Presents};
use super::sharing::Description;
use crate::composition::Shown;
use crate::fences::Fence;
use crate::gpu::{Device, Error};
use crate::shared::{Shared, SharedMemory};

struct Copier {
    recorder: Recorder<Context>,
    lead: Arc<Lead>,
}

impl Presents for Copier {
    fn show(&self, picture: Picture, shown: Shown) {
        window::show(&self.recorder, &self.lead, picture, shown);
    }
}

fn copier(device: &'static Device) -> Result<&'static Copier, NtStatus> {
    static COPIER: OnceLock<Option<Copier>> = OnceLock::new();
    let started = || {
        let recorder = Recorder::new(device, |context| context)
            .inspect_err(|error| tracing::error!("failed to start copying thread: {error}"))
            .ok()?;
        Some(Copier {
            recorder,
            lead: Arc::default(),
        })
    };
    COPIER
        .get_or_init(started)
        .as_ref()
        .ok_or(NtStatus::NO_MEMORY)
}

pub(crate) struct SharedPicture {
    copier: &'static Copier,
    resource: &'static Resource,
}

impl std::fmt::Debug for SharedPicture {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SharedPicture")
            .finish_non_exhaustive()
    }
}

impl SharedPicture {
    pub(crate) fn open(memory: &Shared<SharedMemory>) -> Result<Self, NtStatus> {
        let device = Device::current().ok_or(NtStatus::NOT_SUPPORTED)?;
        let copier = copier(device)?;
        let driver_data = &memory.texture.driver;
        let said = Description::read(driver_data.as_ptr() as u64, driver_data.len() as u32)?;
        let (asked, size) = described(said);
        let backing = memory.backing().ok_or(NtStatus::INVALID_HANDLE)?;
        let opened = || -> Result<Resource, Error> {
            let mut resource = Resource::imported(device, &asked, size, backing)?;
            resource.following = Following::join(device, memory)?;
            Ok(resource)
        };
        let resource = opened().map_err(|error| {
            tracing::warn!("failed to open shared texture: {error}");
            NtStatus::NO_MEMORY
        })?;
        let resource: &'static Resource = Box::leak(Box::new(resource));
        copier.recorder.post(move |context| {
            context.follow(resource);
            Ok(())
        });
        Ok(Self { copier, resource })
    }

    pub(crate) fn show(&self, drawn: Option<(Arc<Fence>, u64)>, shown: Shown) {
        if let Some((fence, value)) = drawn {
            self.copier
                .recorder
                .post(move |context| context.wait(&fence, value));
        }
        let picture = Picture {
            owner: self.copier,
            resource: self.resource,
            layer: 0,
            film: None,
        };
        self.copier.show(picture, shown);
    }
}

impl Drop for SharedPicture {
    fn drop(&mut self) {
        let resource = unsafe { Box::from_raw(std::ptr::from_ref(self.resource).cast_mut()) };
        self.copier.recorder.post(|context| {
            context.discard(Garbage::Resource(resource));
            context.collect();
            Ok(())
        });
        self.copier.recorder.hand_over();
    }
}
