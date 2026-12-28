use rikka_nt_kernel::subsystem::User;

use crate::handles::give;
use crate::machine::gpus;
use crate::status::{Answer, Status};
use crate::structures::{Lent, SliState};

pub(crate) fn resource_handle(device: u64, resource: u64, to: User<u64>) -> Answer {
    gpus()?;
    if device == 0 || resource == 0 {
        return Err(Status::InvalidArgument);
    }
    give(resource, to)
}

pub(crate) fn accept_for_links() -> Answer {
    gpus().map(drop)
}

pub(crate) fn sli_state(_device: u64, to: User<SliState>) -> Answer {
    gpus()?;
    let mut lent = Lent::take(to)?;
    lent.value = SliState {
        word: lent.word(),
        most_groups: 1,
        groups: 1,
        current: 0,
        next: 0,
        previous: 0,
        is_new: 0,
        linked_for_headset: 0,
    };
    lent.give_back()
}

pub(crate) fn has_operation(_device: u64, _operation: u32, to: User<u8>) -> Answer {
    gpus()?;
    Ok(to.write(0)?)
}

pub(crate) fn has_variable_refresh(_device: u64, _surface: u64, to: User<u32>) -> Answer {
    gpus()?;
    Ok(to.write(0)?)
}

pub(crate) fn ray_capability(_device: u64, kind: u32, to: User<u32>, len: u64) -> Answer {
    const NONE: u32 = 0;
    gpus()?;
    if len != size_of::<u32>() as u64 {
        tracing::debug!(kind, len, "unknown capability of tracing rays");
        return Err(Status::InvalidArgument);
    }
    Ok(to.write(NONE)?)
}
