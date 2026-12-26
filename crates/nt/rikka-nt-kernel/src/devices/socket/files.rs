use std::sync::Arc;
use std::sync::atomic::Ordering;

use rikka_nt_abi::NtStatus;
use rikka_nt_files::MappedFile;

use super::{Reader, Socket, Transfer, Work};
use crate::files::File;
use crate::io::{Progress, Request};
use crate::process::Process;

pub(super) fn transmit(
    socket: &Arc<Socket>,
    input: &Reader<'_>,
    request: &Arc<Request>,
) -> Result<Progress, NtStatus> {
    const DISCONNECTS: u32 = 1;
    const FROM_POSITION: u64 = u64::MAX;
    let mut fields = input.fields();
    let (offset, wanted) = (fields.long()?, fields.long()?);
    let _packet_len = fields.half()?;
    let file = fields.handle()?;
    let head = (fields.pointer()?, fields.half()? as usize);
    let tail = (fields.pointer()?, fields.half()? as usize);
    let flags = fields.half()?;
    let mut parts = vec![head];
    if !file.is_null() {
        let object = Process::current().handles.get(file)?;
        let file = object.expect::<File>()?;
        let disk = file.disk()?;
        let offset = match offset {
            FROM_POSITION | 0 => file.position.load(Ordering::Acquire),
            offset => offset,
        };
        let left = disk.attributes()?.len.saturating_sub(offset);
        let len = if wanted == 0 { left } else { wanted.min(left) } as usize;
        if len > 0 {
            let mapped = MappedFile::part(disk, offset, len)
                .map_err(|_| NtStatus::INSUFFICIENT_RESOURCES)?;
            parts.push((mapped.as_ref().as_ptr() as u64, len));
            request.keep(Arc::new(mapped));
        }
    }
    parts.push(tail);
    parts.retain(|(_, len)| *len > 0);
    let transfer = Transfer {
        disconnects: flags & DISCONNECTS != 0,
        ..Transfer::plain(parts)
    };
    if transfer.len() == 0 {
        return Ok(Progress::done(Vec::new()));
    }
    socket.perform(Work::Send { transfer, sent: 0 }, request, true)
}
