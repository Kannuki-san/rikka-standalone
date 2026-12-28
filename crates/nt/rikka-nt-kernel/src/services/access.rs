use rikka_nt_abi::{Handle, NtStatus};

use super::arguments::{DONE, Reply};
use super::token::{read_sid, token};
use crate::access::{Descriptor, Mapping};
use crate::cpu::User;
use crate::process::Process;
use crate::security::{Identity, Sid, Token};

const PART_LIMIT: u32 = 0x1000;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Part {
    level: u16,
    reserved: u16,
    padding: u32,
    kind: u64,
}

unsafe impl rikka_nt_abi::Plain for Part {}

struct Question {
    descriptor: Descriptor,
    identity: Identity,
    wanted: u32,
    mapping: Mapping,
    principal: Option<Sid>,
}

impl Question {
    fn new(
        descriptor: User<u8>,
        identity: Identity,
        wanted: u32,
        mapping: User<[u32; 4]>,
        principal: u64,
    ) -> Result<Self, NtStatus> {
        let principal = (principal != 0).then(|| read_sid(principal));
        Ok(Self {
            descriptor: Descriptor::read(descriptor)?,
            identity,
            wanted,
            mapping: Mapping::new(mapping.read()?),
            principal: principal.transpose()?,
        })
    }

    fn answer(&self, part: Option<[u8; 16]>, to: &Answer) -> Result<(), NtStatus> {
        let checked = self.descriptor.check(
            &self.identity,
            self.wanted,
            &self.mapping,
            self.principal.as_ref(),
            part.as_ref(),
        );
        let (granted, status) = match checked {
            Ok(granted) => (granted, NtStatus::SUCCESS),
            Err(status) => {
                tracing::debug!(
                    wanted = format_args!("{:#x}", self.wanted),
                    user = self.identity.user.to_text(),
                    descriptor = ?self.descriptor,
                    "access denied"
                );
                crate::cpu::trace_caller(status);
                (0, status)
            }
        };
        to.granted.write(granted)?;
        to.status.write(status.0)
    }
}

struct Answer {
    granted: User<u32>,
    status: User<u32>,
}

fn caller() -> Result<Identity, NtStatus> {
    let token = Process::current().acting_token();
    Ok(token.expect::<Token>()?.identity())
}

fn identity_of(handle: Handle) -> Result<Identity, NtStatus> {
    Ok(token(handle)?.expect::<Token>()?.identity())
}

fn need_no_privileges(to: User<[u32; 2]>, len: User<u32>) -> Result<(), NtStatus> {
    const LEAST: u32 = 8;
    if let Some(len) = len.given()
        && len.read()? >= LEAST
    {
        to.write([0, 0])?;
    }
    Ok(())
}

fn first_part(parts: User<Part>, count: u32) -> Result<Option<[u8; 16]>, NtStatus> {
    if count == 0 || parts.is_null() {
        return Ok(None);
    }
    User::new(parts.read()?.kind).read().map(Some)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check(
    descriptor: User<u8>,
    handle: Handle,
    wanted: u32,
    mapping: User<[u32; 4]>,
    privileges: User<[u32; 2]>,
    privileges_len: User<u32>,
    granted: User<u32>,
    status: User<u32>,
) -> Reply {
    need_no_privileges(privileges, privileges_len)?;
    Question::new(descriptor, identity_of(handle)?, wanted, mapping, 0)?
        .answer(None, &Answer { granted, status })?;
    DONE
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check_by_type(
    descriptor: User<u8>,
    principal: u64,
    handle: Handle,
    wanted: u32,
    parts: User<Part>,
    part_count: u32,
    mapping: User<[u32; 4]>,
    privileges: User<[u32; 2]>,
    privileges_len: User<u32>,
    granted: User<u32>,
    status: User<u32>,
) -> Reply {
    need_no_privileges(privileges, privileges_len)?;
    Question::new(descriptor, identity_of(handle)?, wanted, mapping, principal)?
        .answer(first_part(parts, part_count)?, &Answer { granted, status })?;
    DONE
}

fn answer_for_all(question: &Question, parts: User<Part>, count: u32, to: &Answer) -> Reply {
    for index in 0..count.min(PART_LIMIT) as usize {
        let kind = User::new(parts.at(index).read()?.kind).read()?;
        let answer = Answer {
            granted: to.granted.at(index),
            status: to.status.at(index),
        };
        question.answer(Some(kind), &answer)?;
    }
    DONE
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check_by_type_list(
    descriptor: User<u8>,
    principal: u64,
    handle: Handle,
    wanted: u32,
    parts: User<Part>,
    part_count: u32,
    mapping: User<[u32; 4]>,
    privileges: User<[u32; 2]>,
    privileges_len: User<u32>,
    granted: User<u32>,
    status: User<u32>,
) -> Reply {
    need_no_privileges(privileges, privileges_len)?;
    let question = Question::new(descriptor, identity_of(handle)?, wanted, mapping, principal)?;
    answer_for_all(&question, parts, part_count, &Answer { granted, status })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check_and_audit(
    _subsystem: u64,
    _handle: u64,
    _kind: u64,
    _name: u64,
    descriptor: User<u8>,
    wanted: u32,
    mapping: User<[u32; 4]>,
    _is_created: u32,
    granted: User<u32>,
    status: User<u32>,
    audits_close: User<u8>,
) -> Reply {
    Question::new(descriptor, caller()?, wanted, mapping, 0)?
        .answer(None, &Answer { granted, status })?;
    audits_close.write(0)?;
    DONE
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check_by_type_and_audit(
    _subsystem: u64,
    _handle: u64,
    _kind: u64,
    _name: u64,
    descriptor: User<u8>,
    principal: u64,
    wanted: u32,
    _audit: u32,
    _flags: u32,
    parts: User<Part>,
    part_count: u32,
    mapping: User<[u32; 4]>,
    _is_created: u32,
    granted: User<u32>,
    status: User<u32>,
    audits_close: User<u8>,
) -> Reply {
    Question::new(descriptor, caller()?, wanted, mapping, principal)?
        .answer(first_part(parts, part_count)?, &Answer { granted, status })?;
    audits_close.write(0)?;
    DONE
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check_by_type_list_and_audit(
    _subsystem: u64,
    _handle: u64,
    _kind: u64,
    _name: u64,
    descriptor: User<u8>,
    principal: u64,
    wanted: u32,
    _audit: u32,
    _flags: u32,
    parts: User<Part>,
    part_count: u32,
    mapping: User<[u32; 4]>,
    _is_created: u32,
    granted: User<u32>,
    status: User<u32>,
    audits_close: User<u8>,
) -> Reply {
    let question = Question::new(descriptor, caller()?, wanted, mapping, principal)?;
    answer_for_all(&question, parts, part_count, &Answer { granted, status })?;
    audits_close.write(0)?;
    DONE
}

pub(super) fn audit(_subsystem: u64, _handle: u64) -> Reply {
    DONE
}

pub(super) fn query_policy(
    _provider: u64,
    _key: u64,
    _name: u64,
    _kind: u64,
    _to: u64,
    _len: u64,
) -> Reply {
    Err(NtStatus::NOT_FOUND)
}
