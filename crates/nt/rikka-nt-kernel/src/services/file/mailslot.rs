use std::sync::Arc;

use rikka_nt_abi::{Handle, IoStatusBlock, NtStatus, ObjectAttributes};

use super::{CREATED, finish};
use crate::cpu::User;
use crate::devices::mailslot::{self, Limits};
use crate::files::{File, Location, locate};
use crate::objects::{Name, Object};
use crate::process::Process;
use crate::services::arguments::Reply;

#[allow(clippy::too_many_arguments)]
pub(in crate::services) fn create_mailslot(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
    block: User<IoStatusBlock>,
    options: u32,
    quota: u32,
    longest: u32,
    patience: User<i64>,
) -> Reply {
    let name = Name::read(attributes)?;
    let Location::Device(path) = locate(&name)? else {
        return Err(NtStatus::OBJECT_NAME_INVALID);
    };
    let below = |prefix: &str| {
        let head = path.get(..prefix.len())?;
        head.eq_ignore_ascii_case(prefix)
            .then(|| &path[prefix.len()..])
    };
    let slot = below("\\??\\mailslot\\")
        .or_else(|| below("\\device\\mailslot\\"))
        .ok_or(NtStatus::OBJECT_NAME_INVALID)?;
    let limits = Limits {
        quota,
        longest,
        patience: patience
            .given()
            .map(|patience| patience.read())
            .transpose()?,
    };
    let file = File::on_device(mailslot::create(slot, limits)?, access, options);
    let handles = &Process::current().handles;
    let object = Arc::new(Object::File(file));
    handle.write(handles.insert(object, access, name.is_inherited()))?;
    finish(block, NtStatus::SUCCESS, CREATED)
}
