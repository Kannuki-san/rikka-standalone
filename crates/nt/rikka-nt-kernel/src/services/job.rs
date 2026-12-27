use std::sync::Arc;

use rikka_nt_abi::{Handle, NtStatus, ObjectAttributes};

use super::arguments::{DONE, Reply};
use super::fields::Fields;
use super::object::process_of;
use super::process::NtStatusArgument;
use super::room;
use super::sync::{create, open};
use super::system::processes::{Counters, transfers};
use crate::cpu::User;
use crate::objects::{Job, LIMITS_LEN, Object};
use crate::process::Process;

mod class {
    pub(super) const ACCOUNTING: u32 = 1;
    pub(super) const BASIC_LIMITS: u32 = 2;
    pub(super) const PROCESSES: u32 = 3;
    pub(super) const RESTRICTIONS: u32 = 4;
    pub(super) const COMPLETION_PORT: u32 = 7;
    pub(super) const ACCOUNTING_AND_TRANSFERS: u32 = 8;
    pub(super) const EXTENDED_LIMITS: u32 = 9;
    pub(super) const GROUPS: u32 = 11;
    pub(super) const NOTED_LIMITS: u32 = 12;
    pub(super) const FREEZE: u32 = 18;
    pub(super) const RATE_CONTROL: u32 = 15;
}

const BASIC_LIMITS_LEN: usize = 0x40;

pub(super) fn job_of(handle: Handle) -> Result<Arc<Job>, NtStatus> {
    if handle.is_null() {
        return Process::current()
            .jobs()
            .pop()
            .ok_or(NtStatus::ACCESS_DENIED);
    }
    match &*Process::current().handles.get(handle)? {
        Object::Job(job) => Ok(job.clone()),
        _ => Err(NtStatus::OBJECT_TYPE_MISMATCH),
    }
}

pub(super) fn create_job(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
) -> Reply {
    create(handle, access, attributes, |_| {
        Ok(Object::Job(Arc::default()))
    })
}

pub(super) fn open_job(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
) -> Reply {
    open(handle, access, attributes, |object| {
        matches!(object, Object::Job(_))
    })
}

pub(super) fn assign(job: Handle, process: Handle) -> Reply {
    job_of(job)?.assign(&process_of(process)?)?;
    DONE
}

pub(super) fn terminate(job: Handle, status: NtStatusArgument) -> Reply {
    job_of(job)?.terminate(status.0);
    DONE
}

pub(super) fn is_in_job(process: Handle, job: Handle) -> Reply {
    const NOT_IN_JOB: NtStatus = NtStatus(0x0000_0123);
    const IN_JOB: NtStatus = NtStatus(0x0000_0124);
    let process = process_of(process)?;
    let is_member = if job.is_null() {
        !process.jobs().is_empty()
    } else {
        let members = job_of(job)?.processes();
        members.iter().any(|member| member.id() == process.id())
    };
    Ok(if is_member { IN_JOB } else { NOT_IN_JOB })
}

fn accounting(job: &Job) -> Fields {
    let processes = job.processes();
    let counters = processes
        .iter()
        .map(|process| Counters::of(process))
        .collect::<Vec<_>>();
    let sum = |value: fn(&Counters) -> u64| counters.iter().map(value).sum::<u64>();
    let (user, kernel) = (sum(|known| known.user), sum(|known| known.kernel));
    Fields::default()
        .word(user)
        .word(kernel)
        .word(user)
        .word(kernel)
        .half(sum(|known| known.faults.into()) as u32)
        .half(job.total())
        .half(processes.len() as u32)
        .half(0)
}

pub(super) fn query(job: Handle, class: u32, to: User<u8>, len: u32, returned: User<u32>) -> Reply {
    room::touch(to, len.into(), 4)?;
    room::touch_len(returned)?;
    let job = job_of(job)?;
    let fields = match class {
        class::ACCOUNTING => accounting(&job),
        class::BASIC_LIMITS => Fields::default().bytes(&job.limits()[..BASIC_LIMITS_LEN]),
        class::EXTENDED_LIMITS => Fields::default().bytes(&job.limits()),
        class::PROCESSES => {
            const HEADER_LEN: usize = 8;
            let processes = job.processes();
            let room = (len as usize).saturating_sub(HEADER_LEN) / 8;
            let listed = processes.len().min(room);
            let header = Fields::default()
                .half(processes.len() as u32)
                .half(listed as u32);
            let list = processes[..listed]
                .iter()
                .fold(header, |fields, process| fields.word(process.id().into()));
            list.reply(to, len, returned)?;
            return if listed < processes.len() {
                Err(NtStatus::BUFFER_OVERFLOW)
            } else {
                DONE
            };
        }
        class::RESTRICTIONS => Fields::default().half(job.restrictions()),
        class::ACCOUNTING_AND_TRANSFERS => match job.processes().first() {
            Some(process) => transfers(accounting(&job), process),
            None => (0..6).fold(accounting(&job), |fields, _| fields.word(0)),
        },
        class::GROUPS => Fields::default().short(0),
        class::RATE_CONTROL => Fields::default().word(0),
        class => {
            tracing::debug!(class, "unknown job information");
            return Err(NtStatus::INVALID_INFO_CLASS);
        }
    };
    fields.reply(to, len, returned)
}

pub(super) fn set(job: Handle, class: u32, from: User<u8>, len: u32) -> Reply {
    let job = job_of(job)?;
    match class {
        class::BASIC_LIMITS | class::EXTENDED_LIMITS => {
            let wanted = if class == class::BASIC_LIMITS {
                BASIC_LIMITS_LEN
            } else {
                LIMITS_LEN
            };
            if len as usize != wanted {
                return Err(NtStatus::INFO_LENGTH_MISMATCH);
            }
            job.set_limits(&from.read_all(wanted)?);
        }
        class::RESTRICTIONS => job.restrict(from.cast().read()?),
        class::COMPLETION_PORT => {
            let [key, port] = from.cast::<[u64; 2]>().read()?;
            let port = Process::current().handles.get(Handle(port))?;
            job.report_to(port, key)?;
        }
        class::NOTED_LIMITS => {
            const NOTES_MEMORY: u32 = 0x200;
            const MEMORY_AT: usize = 0x18;
            const FLAGS_AT: usize = 0x28;
            let flags = from.byte_offset(FLAGS_AT).cast::<u32>().read()?;
            let limit = from.byte_offset(MEMORY_AT).cast::<u64>().read()?;
            job.note_memory((flags & NOTES_MEMORY != 0).then_some(limit));
        }
        class::FREEZE => {
            const CHANGES: u32 = 1;
            const FREEZE_AT: usize = 4;
            let freezes = from.byte_offset(FREEZE_AT).read()? != 0;
            if from.cast::<u32>().read()? & CHANGES != 0 {
                job.freeze(freezes);
            }
        }
        class => tracing::debug!(class, "job setting has no effect"),
    }
    DONE
}

pub(super) fn create_set(_count: u32, _jobs: u64, _flags: u32) -> Reply {
    DONE
}
