use rikka_nt_kernel::subsystem::{Argument, User, Width};

use crate::machine::{Gpu, gpus};
use crate::status::{Answer, Status};

const STEP: u64 = 0x10;
const LONGEST_LIST: usize = 64;

macro_rules! handles {
    ($($(#[$note:meta])* $name:ident from $first:literal or $other:ident,)*) => {
        $(
            $(#[$note])*
            #[derive(Clone, Copy, Debug)]
            pub(crate) struct $name(u64);

            impl Argument for $name {
                fn from_raw(raw: u64) -> Self {
                    Self(raw)
                }
            }

            impl $name {
                pub(crate) fn of(gpu: &Gpu) -> Self {
                    Self($first + gpu.index as u64 * STEP)
                }

                pub(crate) fn gpu(self) -> Result<&'static Gpu, Status> {
                    let mut gpus = gpus()?.iter();
                    if self.0 == 0 {
                        return Err(Status::InvalidArgument);
                    }
                    gpus.find(|gpu| Self::of(gpu).0 == self.0)
                        .ok_or(Status::$other)
                }

                pub(crate) fn raw(self) -> u64 {
                    self.0
                }
            }
        )*
    };
}

handles! {
    PhysicalGpu from 0x1_0000 or ExpectedPhysicalGpuHandle,
    LogicalGpu from 0x2_0000 or ExpectedLogicalGpuHandle,
    Display from 0x3_0000 or ExpectedDisplayHandle,
}

pub(crate) fn give(handle: u64, to: User<u64>) -> Answer {
    Ok(Width::of_process().write(to.address(), handle)?)
}

pub(crate) fn give_all(
    handles: impl Iterator<Item = u64>,
    to: User<u64>,
    count: User<u32>,
) -> Answer {
    let width = Width::of_process();
    let mut len = 0;
    for (index, handle) in handles.take(LONGEST_LIST).enumerate() {
        width.write(width.slot(to.address(), index), handle)?;
        len += 1;
    }
    Ok(count.write(len)?)
}
