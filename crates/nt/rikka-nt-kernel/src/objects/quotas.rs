use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rikka_nt_abi::NtStatus;
use rustix::time::Timespec;

use super::Job;
use crate::process::Process;

#[derive(Debug)]
pub(crate) struct CommitLimits {
    own: AtomicU64,
    is_shared: AtomicBool,
}

impl Default for CommitLimits {
    fn default() -> Self {
        Self {
            own: AtomicU64::new(u64::MAX),
            is_shared: AtomicBool::new(false),
        }
    }
}

impl CommitLimits {
    pub(super) fn narrow(&self, own: Option<u64>, is_shared: bool) {
        self.own
            .fetch_min(own.unwrap_or(u64::MAX), Ordering::AcqRel);
        self.is_shared.fetch_or(is_shared, Ordering::AcqRel);
    }
}

pub(crate) fn may_commit(process: &Process, len: usize) -> Result<(), NtStatus> {
    let limits = &process.commit_limits;
    let own = limits.own.load(Ordering::Acquire);
    let is_shared = limits.is_shared.load(Ordering::Acquire);
    if own == u64::MAX && !is_shared {
        return Ok(());
    }
    let wanted = process.memory.committed().saturating_add(len) as u64;
    let is_refused = process
        .jobs()
        .iter()
        .any(|job| job.refuses_memory(process, wanted, len as u64));
    if is_refused {
        return Err(NtStatus::COMMITMENT_LIMIT);
    }
    Ok(())
}

const NANOSECONDS_PER_TICK: u64 = 100;
const NANOSECONDS: u64 = 1_000_000_000;

pub(super) fn time_used(process: &Process) -> u64 {
    let clock = clock_of(process);
    let mut time: libc::timespec = unsafe { std::mem::zeroed() };
    if unsafe { libc::clock_gettime(clock, &raw mut time) } != 0 {
        return 0;
    }
    (time.tv_sec as u64 * NANOSECONDS + time.tv_nsec as u64) / NANOSECONDS_PER_TICK
}

fn clock_of(process: &Process) -> libc::clockid_t {
    let mut clock = 0;
    unsafe { libc::clock_getcpuclockid(process.host_id(), &raw mut clock) };
    clock
}

fn sleep_until_used(ticks: u64) {
    let nanoseconds = ticks.saturating_mul(NANOSECONDS_PER_TICK);
    let at = Timespec {
        tv_sec: (nanoseconds / NANOSECONDS) as i64,
        tv_nsec: (nanoseconds % NANOSECONDS) as i64,
    };
    unsafe {
        libc::clock_nanosleep(
            libc::CLOCK_PROCESS_CPUTIME_ID,
            libc::TIMER_ABSTIME,
            (&raw const at).cast(),
            std::ptr::null_mut(),
        )
    };
}

pub(super) fn guard_time(job: Arc<Job>) {
    let guard = std::thread::Builder::new().name("rikka-nt-quota".into());
    let guarded = rikka_nt_shared::spawn(guard, move || {
        let process = Process::current();
        while let Some(left) = job.time_left(process) {
            if left == 0 {
                job.run_out_of_time(process);
                return;
            }
            sleep_until_used(time_used(process) + left);
        }
    });
    if let Err(error) = guarded {
        tracing::warn!("failed to watch time of job: {error}");
    }
}
