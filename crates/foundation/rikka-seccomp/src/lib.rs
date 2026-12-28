//! System-call filters for programs that run what they do not trust.

use std::io;

use libc::{c_long, c_uint, sock_filter, sock_fprog};

const ARCHITECTURE_AT: u32 = 4;
const CALL_AT: u32 = 0;
const X86_64: u32 = 0xC000_003E;
const X32_CALLS: u32 = 0x4000_0000;
const DENIED: c_uint = libc::SECCOMP_RET_ERRNO | libc::EPERM as c_uint;

/// A filter that refuses some system calls with `EPERM` and lets the others through. Calls of
/// another architecture, which would go around it, end the process.
#[derive(Clone)]
pub struct Filter(Vec<sock_filter>);

impl Filter {
    /// The filter refusing `calls`, at most 250 of them.
    #[must_use]
    pub fn denying(calls: &[c_long]) -> Filter {
        assert!(calls.len() <= 250, "a filter jumps over at most 255 steps");
        let load = |at| step(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, at, 0, 0);
        let answer = |verdict| step(libc::BPF_RET | libc::BPF_K, verdict, 0, 0);
        let equal =
            |value, yes, no| step(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, value, yes, no);
        let denied_after = |checks: usize| checks as u8 + 1;

        let mut steps = vec![
            load(ARCHITECTURE_AT),
            equal(X86_64, 1, 0),
            answer(libc::SECCOMP_RET_KILL_PROCESS),
            load(CALL_AT),
            step(
                libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K,
                X32_CALLS,
                denied_after(calls.len()),
                0,
            ),
        ];
        for (index, call) in calls.iter().enumerate() {
            let left = calls.len() - index - 1;
            steps.push(equal(*call as u32, denied_after(left), 0));
        }
        steps.extend([answer(libc::SECCOMP_RET_ALLOW), answer(DENIED)]);
        Filter(steps)
    }

    /// Filters the calling thread and what it starts from here on. The thread must have given up
    /// gaining privileges.
    pub fn apply(&self) -> io::Result<()> {
        let mut steps = self.0.clone();
        let program = sock_fprog {
            len: steps.len() as u16,
            filter: steps.as_mut_ptr(),
        };
        let applied = unsafe {
            libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::SECCOMP_MODE_FILTER,
                &raw const program,
            )
        };
        match applied < 0 {
            true => Err(io::Error::last_os_error()),
            false => Ok(()),
        }
    }

    /// The filter as the kernel's array of `sock_filter`, for a launcher that applies it.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0
            .iter()
            .flat_map(|step| {
                let [code_low, code_high] = step.code.to_ne_bytes();
                let [a, b, c, d] = step.k.to_ne_bytes();
                [code_low, code_high, step.jt, step.jf, a, b, c, d]
            })
            .collect()
    }
}

impl std::fmt::Debug for Filter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Filter")
            .field("steps", &self.0.len())
            .finish()
    }
}

fn step(code: u32, k: u32, jt: u8, jf: u8) -> sock_filter {
    sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    }
}
