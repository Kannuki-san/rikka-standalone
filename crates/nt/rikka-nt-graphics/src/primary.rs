use rikka_nt_abi::{NtStatus, Plain};
use rikka_nt_kernel::subsystem::{DONE, Reply, User};

const SHARED: u32 = 0x4000_0fc0;
const OPENED: [u32; 2] = [0x4000_1000, 0x4000_1040];

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Describe {
    pub(crate) device: u32,
    pub(crate) shared: u32,
    pub(crate) runtime_data: u64,
    pub(crate) runtime_data_len: u32,
    pub(crate) all_driver_data_len: u32,
    pub(crate) driver_data_len: u32,
    pub(crate) allocation_count: u32,
}

unsafe impl Plain for Describe {}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Open {
    pub(crate) device: u32,
    pub(crate) shared: u32,
    pub(crate) allocation_count: u32,
    pub(crate) padding: u32,
    pub(crate) allocations: u64,
    pub(crate) runtime_data: u64,
    pub(crate) runtime_data_len: u32,
    pub(crate) more_padding: u32,
    pub(crate) driver_data: u64,
    pub(crate) driver_data_len: u32,
    pub(crate) yet_more_padding: u32,
    pub(crate) all_driver_data: u64,
    pub(crate) all_driver_data_len: u32,
    pub(crate) resource: u32,
}

unsafe impl Plain for Open {}

pub(crate) fn share(request: User<[u32; 3]>) -> Reply {
    let [adapter, source, _] = request.read()?;
    request.write([adapter, source, SHARED])?;
    DONE
}

pub(crate) fn describe(request: User<Describe>) -> Reply {
    let asked = request.read()?;
    if asked.shared != SHARED {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    request.write(Describe {
        runtime_data_len: 0,
        all_driver_data_len: 0,
        driver_data_len: 0,
        allocation_count: 1,
        ..asked
    })?;
    DONE
}

pub(crate) fn open(request: User<Open>) -> Reply {
    let asked = request.read()?;
    if asked.shared != SHARED || asked.allocation_count != 1 {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let [resource, allocation] = OPENED;
    User::<u32>::new(asked.allocations).write(allocation)?;
    request.write(Open {
        all_driver_data_len: 0,
        resource,
        ..asked
    })?;
    DONE
}
