use rikka_sync::Mutex;
use rikka_vulkan::vk;

use crate::device::{device, device_of};

#[derive(Debug, Default)]
pub(crate) struct Signals(Mutex<Vec<Signal>>);

#[derive(Clone, Copy, Debug)]
struct Signal {
    semaphore: vk::Semaphore,
    fence: vk::Fence,
}

impl Signal {
    unsafe fn new(fns: &rikka_vulkan::Device) -> Result<Self, vk::Result> {
        let mut export = vk::ExportSemaphoreCreateInfo::default()
            .handle_types(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD);
        let information = vk::SemaphoreCreateInfo::default().push_next(&mut export);
        let semaphore = unsafe { fns.create_semaphore(&information) }?;
        let fence = unsafe { fns.create_fence(&vk::FenceCreateInfo::default()) }
            .inspect_err(|_| unsafe { fns.destroy_semaphore(semaphore) })?;
        Ok(Self { semaphore, fence })
    }

    unsafe fn destroy(self, fns: &rikka_vulkan::Device) {
        unsafe {
            fns.destroy_semaphore(self.semaphore);
            fns.destroy_fence(self.fence);
        }
    }
}

impl Signals {
    pub(crate) unsafe fn destroy(&self, fns: &rikka_vulkan::Device) {
        for signal in self.0.lock().drain(..) {
            unsafe { signal.destroy(fns) };
        }
    }
}

pub(crate) unsafe extern "system" fn acquire(
    handle: vk::Device,
    _image: vk::Image,
    done: i32,
    semaphore: vk::Semaphore,
    fence: vk::Fence,
) -> vk::Result {
    let Some(device) = device(handle) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let copy = || match done {
        ..0 => -1,
        done => unsafe { libc::fcntl(done, libc::F_DUPFD_CLOEXEC, 0) },
    };
    let mut result = vk::Result::SUCCESS;
    if semaphore != vk::Semaphore::null() {
        let import = vk::ImportSemaphoreFdInfoKHR::default()
            .semaphore(semaphore)
            .flags(vk::SemaphoreImportFlags::TEMPORARY)
            .handle_type(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD)
            .fd(copy());
        result = unsafe { (device.fns.commands().import_semaphore_fd)(handle, &import) };
    }
    if fence != vk::Fence::null() && result == vk::Result::SUCCESS {
        let import = vk::ImportFenceFdInfoKHR::default()
            .fence(fence)
            .flags(vk::FenceImportFlags::TEMPORARY)
            .handle_type(vk::ExternalFenceHandleTypeFlags::SYNC_FD)
            .fd(copy());
        result = unsafe { (device.fns.commands().import_fence_fd)(handle, &import) };
    }
    if done >= 0 {
        unsafe { libc::close(done) };
    }
    result
}

pub(crate) unsafe extern "system" fn release(
    queue: vk::Queue,
    wait_count: u32,
    waits: *const vk::Semaphore,
    _image: vk::Image,
    done: *mut i32,
) -> vk::Result {
    let Some((device, _)) = device_of(queue) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let result = unsafe { signal(&device, queue, wait_count, waits) };
    match result {
        Ok(file) => {
            unsafe { done.write(file) };
            vk::Result::SUCCESS
        }
        Err(error) => error,
    }
}

unsafe fn signal(
    device: &crate::device::Device,
    queue: vk::Queue,
    wait_count: u32,
    waits: *const vk::Semaphore,
) -> Result<i32, vk::Result> {
    let fns = &device.fns;
    let free = {
        let mut known = device.signals.0.lock();
        let at = known
            .iter()
            .position(|known| unsafe { fns.get_fence_status(known.fence) }.unwrap_or(false));
        at.map(|at| known.swap_remove(at))
    };
    let signal = match free {
        Some(signal) => signal,
        None => unsafe { Signal::new(fns) }?,
    };
    let Signal { semaphore, fence } = signal;
    let waits = match wait_count {
        0 => &[],
        count => unsafe { std::slice::from_raw_parts(waits, count as usize) },
    };
    let stages = vec![vk::PipelineStageFlags::ALL_COMMANDS; waits.len()];
    let signals = [semaphore];
    let submit = vk::SubmitInfo::default()
        .wait_semaphores(waits)
        .wait_dst_stage_mask(&stages)
        .signal_semaphores(&signals);
    let submitted = unsafe {
        fns.reset_fences(&[fence])
            .and_then(|()| device.replaced.queue_submit(queue, &[submit], fence))
    };
    if let Err(error) = submitted {
        unsafe { signal.destroy(fns) };
        return Err(error);
    }
    let ask = vk::SemaphoreGetFdInfoKHR::default()
        .semaphore(semaphore)
        .handle_type(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD);
    let mut file = -1;
    let result =
        unsafe { (device.fns.commands().get_semaphore_fd)(device.handle, &ask, &mut file) };
    device.signals.0.lock().push(signal);
    result.ok().map(|()| file)
}
