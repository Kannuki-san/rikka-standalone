use ash::vk;
use rikka_sync::Mutex;

use crate::device::{device, device_of};

/// Semaphores that carry the end of a drawing out of the device, with fences
/// that tell when they can be used again.
#[derive(Debug, Default)]
pub(crate) struct Signals(Mutex<Vec<(vk::Semaphore, vk::Fence)>>);

/// Lets a program draw into a buffer once whoever had it last is done.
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
        result = unsafe { (device.semaphore_fd.import_semaphore_fd_khr)(handle, &import) };
    }
    if fence != vk::Fence::null() && result == vk::Result::SUCCESS {
        let import = vk::ImportFenceFdInfoKHR::default()
            .fence(fence)
            .flags(vk::FenceImportFlags::TEMPORARY)
            .handle_type(vk::ExternalFenceHandleTypeFlags::SYNC_FD)
            .fd(copy());
        result = unsafe { (device.fence_fd.import_fence_fd_khr)(handle, &import) };
    }
    if done >= 0 {
        unsafe { libc::close(done) };
    }
    result
}

/// Tells when a program has finished drawing into a buffer.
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
            .position(|(_, fence)| unsafe { fns.get_fence_status(*fence) }.unwrap_or(false));
        at.map(|at| known.swap_remove(at))
    };
    let (semaphore, fence) = match free {
        Some((semaphore, fence)) => {
            unsafe { fns.reset_fences(&[fence]) }?;
            (semaphore, fence)
        }
        None => {
            let mut export = vk::ExportSemaphoreCreateInfo::default()
                .handle_types(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD);
            let information = vk::SemaphoreCreateInfo::default().push_next(&mut export);
            unsafe {
                (
                    fns.create_semaphore(&information, None)?,
                    fns.create_fence(&vk::FenceCreateInfo::default(), None)?,
                )
            }
        }
    };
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
    unsafe { fns.queue_submit(queue, &[submit], fence) }?;
    let ask = vk::SemaphoreGetFdInfoKHR::default()
        .semaphore(semaphore)
        .handle_type(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD);
    let mut file = -1;
    let result =
        unsafe { (device.semaphore_fd.get_semaphore_fd_khr)(device.handle, &ask, &mut file) };
    device.signals.0.lock().push((semaphore, fence));
    result.result_with_success(file)
}
