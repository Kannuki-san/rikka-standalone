use rikka_nt_abi::NtStatus;
use rustix::event::{PollFd, PollFlags};
use rustix::fs::{FileType, OFlags};
use rustix::net::RecvFlags;
use rustix::pipe::{PipeFlags, SpliceFlags};

use super::{Disk, FileKind, refused};
use crate::devices::pipe::DOES_NOT_WAIT;
use crate::devices::pipe::class::{LOCAL, MODES, STANDARD};
use crate::io::Progress;
use crate::services::Fields;

const CONNECTED: u32 = 3;
const CAPACITY: u32 = 0x1_0000;

impl Disk {
    pub(crate) fn is_pipe(&self) -> bool {
        matches!(self.kind(), FileKind::Pipe | FileKind::Terminal)
    }

    fn waiting(&self) -> Result<usize, NtStatus> {
        rustix::io::ioctl_fionread(self)
            .map(|len| len as usize)
            .map_err(refused)
    }

    pub(crate) fn expect_bytes(&self) -> Result<(), NtStatus> {
        if !self.is_impatient() {
            return Ok(());
        }
        let mut polled = [PollFd::new(self, PollFlags::IN)];
        match rustix::event::poll(&mut polled, Some(&Default::default())) {
            Ok(0) => Err(NtStatus::PIPE_EMPTY),
            _ => Ok(()),
        }
    }

    pub(crate) fn query_pipe(&self, class: u32) -> Option<Fields> {
        const BYTES: u32 = 0;
        const BOTH_WAYS: u32 = 2;
        const UNLIMITED: u32 = 255;
        const CLIENT: u32 = 0;
        let waiting = self.waiting().unwrap_or_default();
        Some(match class {
            STANDARD => Fields::default()
                .word(CAPACITY.into())
                .word(waiting as u64)
                .half(1)
                .byte(0)
                .byte(0)
                .short(0),
            MODES => Fields::default()
                .half(BYTES)
                .half(u32::from(self.is_impatient())),
            LOCAL => {
                let flags = rustix::fs::fcntl_getfl(self).unwrap_or(OFlags::RDWR);
                let directions = match flags & OFlags::RWMODE {
                    flags if flags == OFlags::WRONLY => 0,
                    flags if flags == OFlags::RDONLY => 1,
                    _ => BOTH_WAYS,
                };
                Fields::default()
                    .half(BYTES)
                    .half(directions)
                    .half(UNLIMITED)
                    .half(1)
                    .half(CAPACITY)
                    .half(waiting as u32)
                    .half(CAPACITY)
                    .half(CAPACITY)
                    .half(CONNECTED)
                    .half(CLIENT)
            }
            _ => return None,
        })
    }

    pub(crate) fn set_pipe_modes(&self, bytes: &[u8]) -> Result<(), NtStatus> {
        let [reads, waits] = bytes
            .as_chunks::<4>()
            .0
            .first_chunk()
            .ok_or(NtStatus::INFO_LENGTH_MISMATCH)?
            .map(u32::from_le_bytes);
        if reads != 0 {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        self.set_impatient(waits == DOES_NOT_WAIT);
        Ok(())
    }

    pub(crate) fn peek(&self, capacity: usize) -> Result<Progress, NtStatus> {
        const HEADER_LEN: usize = 16;
        let waiting = self.waiting()?;
        if waiting == 0 {
            let mut polled = [PollFd::new(self, PollFlags::IN)];
            rustix::event::poll(&mut polled, Some(&Default::default())).map_err(refused)?;
            if polled[0].revents().intersects(PollFlags::HUP) {
                return Err(NtStatus::PIPE_BROKEN);
            }
        }
        let mut bytes = Vec::with_capacity(HEADER_LEN);
        for word in [CONNECTED, waiting as u32, 0, 0] {
            bytes.extend(word.to_le_bytes());
        }
        let room = capacity.saturating_sub(HEADER_LEN).min(waiting);
        if room > 0 {
            bytes.extend(self.shown(room)?);
        }
        Ok(Progress::Done {
            status: if room < waiting {
                NtStatus::BUFFER_OVERFLOW
            } else {
                NtStatus::SUCCESS
            },
            bytes,
        })
    }

    fn shown(&self, len: usize) -> Result<Vec<u8>, NtStatus> {
        let mut bytes = vec![0; len.min(CAPACITY as usize)];
        let stat = rustix::fs::fstat(self).map_err(refused)?;
        let len = match FileType::from_raw_mode(stat.st_mode) {
            FileType::Socket => {
                let peeked = rustix::net::recv(self, &mut bytes[..], RecvFlags::PEEK);
                peeked.map_err(refused)?.0
            }
            FileType::Fifo => {
                let (from, to) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC).map_err(refused)?;
                let flags = SpliceFlags::NONBLOCK;
                match rustix::pipe::tee(self, &to, bytes.len(), flags).map_err(refused)? {
                    0 => 0,
                    len => rustix::io::read(&from, &mut bytes[..len]).map_err(refused)?,
                }
            }
            _ => 0,
        };
        bytes.truncate(len);
        Ok(bytes)
    }
}
