use rikka_nt_com::{HResult, Outcome, status_of, text_at, this};
use rikka_nt_kernel::subsystem::User;

use crate::device::{Device, give_device};
use crate::endpoint::{Direction, Endpoint};
use crate::text::give;

const BUS: &str = r"\\?\swd#mmdevapi#";

pub(crate) const fn class_of(direction: Direction) -> &'static str {
    match direction {
        Direction::Render => "{e6327cad-dcec-4949-ae8a-991e976a79d2}",
        Direction::Capture => "{2eef81be-33fa-4800-9670-1cd474972c3f}",
    }
}

fn path_of(endpoint: &Endpoint) -> String {
    let class = class_of(endpoint.direction);
    format!(r"\\?\SWD#MMDEVAPI#{}#{class}", endpoint.id())
}

fn endpoint_id(path: &str) -> &str {
    path.strip_prefix(BUS)
        .and_then(|rest| rest.split('#').next())
        .unwrap_or(path)
}

fn id_at(path: u64) -> Outcome<String> {
    let path = text_at(path)?.to_ascii_lowercase();
    Ok(endpoint_id(&path).to_owned())
}

pub(crate) fn of_device(device: u64, to: User<u64>) -> u32 {
    let done = || give(&path_of(&this::<Device>(device)?.endpoint), to);
    status_of(done())
}

pub(crate) fn device(path: u64, to: User<u64>) -> u32 {
    let done = || give_device(&text_at(path)?, to);
    status_of(done())
}

pub(crate) fn id(path: u64, to: User<u64>) -> u32 {
    let done = || give(&id_at(path)?, to);
    status_of(done())
}

pub(crate) fn of_id(id: u64, to: User<u64>) -> u32 {
    let done = || {
        let endpoint = Endpoint::find(&text_at(id)?)?.ok_or(HResult::NOT_FOUND)?;
        give(&path_of(&endpoint), to)
    };
    status_of(done())
}
