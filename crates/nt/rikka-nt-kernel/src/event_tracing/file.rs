use std::fs::File;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;

use rikka_nt_abi::NtStatus;
use rikka_nt_etl::{Buffer, BufferKind, FileHeader};
use rikka_nt_shared::Descriptor;

use super::collectors::Request;
use crate::counter;
use crate::process::Process;
use crate::session::Session;
use crate::shared_data::{interrupt_time, system_time};
use crate::thread::current_thread_id;
use crate::topology::Topology;

#[derive(Debug)]
pub(super) struct LogFile {
    file: Descriptor,
    end: u64,
    buffers: u32,
}

mod mode {
    pub(super) const IS_CIRCULAR: u32 = 2;
}

impl LogFile {
    pub(super) fn create(path: &Path, request: &Request, number: u16) -> Result<Self, NtStatus> {
        let len = request.settings.buffer_len();
        let mut head = Buffer::new(BufferKind::FileHeader, len, number);
        if !head.push(&Self::header(request, path)) {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .map_err(|error| {
                tracing::debug!("failed to create {}: {error}", path.display());
                NtStatus::OBJECT_PATH_NOT_FOUND
            })?;
        let mut file = Self {
            file: OwnedFd::from(file).into(),
            end: 0,
            buffers: 0,
        };
        let head = head.finish(0, request.clock.now());
        if file.append(&head, 0, 0) {
            Ok(file)
        } else {
            Err(NtStatus::DISK_FULL)
        }
    }

    fn header(request: &Request, path: &Path) -> Vec<u8> {
        const MEGA: u64 = 1_000_000;
        let now = system_time() as u64;
        let header = FileHeader {
            buffer_len: request.settings.buffer_len() as u32,
            build: Session::current().build.into(),
            processors: Topology::current().processor_count(),
            mode: request.settings.mode,
            most_megabytes: request.settings.most_megabytes,
            megahertz: (counter::cycles_a_second() / MEGA) as u32,
            session: &request.name,
            path: &Session::current().dos_path(path),
            boot_time: now - interrupt_time(),
            start_time: now,
            frequency: counter::FREQUENCY,
            clock: request.clock.number(),
        };
        let writer = [Process::current().id(), current_thread_id()];
        header.event(writer, request.clock.now())
    }

    pub(super) fn append(&mut self, buffer: &[u8], mode: u32, most_megabytes: u32) -> bool {
        const MEGA: u64 = 1 << 20;
        let len = buffer.len() as u64;
        let is_full = most_megabytes != 0 && self.end + len > u64::from(most_megabytes) * MEGA;
        if is_full && mode & mode::IS_CIRCULAR == 0 {
            return false;
        }
        if is_full {
            self.end = len;
        }
        match rustix::io::pwrite(self.file.as_fd(), buffer, self.end) {
            Ok(_) => {
                self.end += len;
                self.buffers = self.buffers.max((self.end / len) as u32);
                true
            }
            Err(error) => {
                tracing::warn!("failed to write events: {error}");
                false
            }
        }
    }

    pub(super) fn finish(self) {
        let [end_at, buffers_at] = FileHeader::LATER.map(|at| at as u64);
        let end = (system_time() as u64).to_le_bytes();
        let written = rustix::io::pwrite(self.file.as_fd(), &end, end_at).and_then(|_| {
            let buffers = self.buffers.to_le_bytes();
            rustix::io::pwrite(self.file.as_fd(), &buffers, buffers_at)
        });
        if let Err(error) = written {
            tracing::warn!("failed to complete file of events: {error}");
        }
    }
}
