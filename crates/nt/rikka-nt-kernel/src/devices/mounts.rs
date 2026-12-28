use crate::text::{from_utf16_bytes_lossy, to_utf16_bytes};
use std::sync::Arc;

use rikka_nt_abi::NtStatus;

use super::{Control, Device};
use crate::drives::Drive;
use crate::io::{Progress, Request};
use crate::session::Session;

mod call {
    pub(super) const POINTS: u32 = 0x006d_0008;
    pub(super) const LETTER: u32 = 0x006d_0030;
    pub(super) const EVERY_FOLDER: u32 = 0x006d_0034;
}

#[derive(Debug)]
pub(super) struct Mounts;

impl Device for Mounts {
    fn control(&self, call: Control, _request: &Arc<Request>) -> Result<Progress, NtStatus> {
        let bytes = match call.code {
            call::POINTS => points(&Point::read(&call.input)?),
            call::LETTER | call::EVERY_FOLDER => letter(&call.input)?,
            code => {
                tracing::warn!(
                    code = format_args!("{code:#x}"),
                    "unknown call of mount manager"
                );
                return Err(NtStatus::INVALID_DEVICE_REQUEST);
            }
        };
        Ok(fitted(bytes, call.capacity))
    }
}

fn fitted(mut bytes: Vec<u8>, capacity: usize) -> Progress {
    const HEAD_LEN: usize = 8;
    if bytes.len() <= capacity {
        return Progress::done(bytes);
    }
    bytes.truncate(HEAD_LEN.min(capacity));
    Progress::Done {
        status: NtStatus::BUFFER_OVERFLOW,
        bytes,
    }
}

#[derive(Debug, Default)]
struct Point {
    link: String,
    device: String,
}

impl Point {
    const LEN: usize = 24;

    fn read(input: &[u8]) -> Result<Self, NtStatus> {
        const LINK_AT: usize = 0;
        const DEVICE_AT: usize = 16;
        let field = |at: usize| {
            let head = input.get(at..at + 6).ok_or(NtStatus::INVALID_PARAMETER)?;
            let offset = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
            let len = usize::from(u16::from_le_bytes([head[4], head[5]]));
            if len == 0 {
                return Ok(String::new());
            }
            let bytes = input.get(offset..offset + len);
            bytes
                .map(from_utf16_bytes_lossy)
                .ok_or(NtStatus::INVALID_PARAMETER)
        };
        Ok(Self {
            link: field(LINK_AT)?,
            device: field(DEVICE_AT)?,
        })
    }

    fn is_like(&self, drive: &Drive, link: &str) -> bool {
        let is_same = |wanted: &str, name: &str| {
            wanted.is_empty() || name.eq_ignore_ascii_case(wanted.trim_end_matches('\\'))
        };
        is_same(&self.link, link) && is_same(&self.device, &drive.device)
    }
}

fn points(wanted: &Point) -> Vec<u8> {
    const HEAD_LEN: usize = 8;
    let drives = Session::current().drives.all();
    let found: Vec<_> = drives
        .iter()
        .flat_map(|drive| {
            let letter = format!("\\DosDevices\\{}:", drive.letter);
            [letter, format!("\\??\\{}", drive.name)].map(|link| (drive, link))
        })
        .filter(|(drive, link)| wanted.is_like(drive, link))
        .collect();
    let mut heads = Vec::new();
    let mut texts = Vec::new();
    let texts_at = HEAD_LEN + found.len() * Point::LEN;
    for (drive, link) in &found {
        let identifier = drive.name.as_bytes().to_vec();
        for contents in [
            to_utf16_bytes(link),
            identifier,
            to_utf16_bytes(&drive.device),
        ] {
            let at = (texts_at + texts.len()) as u32;
            heads.extend(at.to_le_bytes());
            heads.extend((contents.len() as u32).to_le_bytes());
            texts.extend(contents);
        }
    }
    let len = (texts_at + texts.len()) as u32;
    let mut bytes = len.to_le_bytes().to_vec();
    bytes.extend((found.len() as u32).to_le_bytes());
    bytes.extend(heads);
    bytes.extend(texts);
    bytes
}

fn letter(input: &[u8]) -> Result<Vec<u8>, NtStatus> {
    let (len, name) = input
        .split_first_chunk()
        .ok_or(NtStatus::INVALID_PARAMETER)?;
    let name = name
        .get(..usize::from(u16::from_le_bytes(*len)))
        .ok_or(NtStatus::INVALID_PARAMETER)?;
    let name = from_utf16_bytes_lossy(name);
    let drive = Session::current()
        .drives
        .find(|drive| {
            let is_name = |known: &str| name.trim_end_matches('\\').eq_ignore_ascii_case(known);
            is_name(&drive.device) || is_name(&format!("\\??\\{}", drive.name))
        })
        .ok_or(NtStatus::OBJECT_NAME_NOT_FOUND)?;
    let folders = to_utf16_bytes(&format!("{}:\0\0", drive.letter));
    let mut bytes = (folders.len() as u32).to_le_bytes().to_vec();
    bytes.extend(folders);
    Ok(bytes)
}
