use rikka_nt_abi::NtStatus;

use super::arguments::{DONE, Reply};
use crate::atoms::{Atom, is_number};
use crate::cpu::{User, copy_in};
use crate::session::Session;
use crate::text::from_utf16_bytes;

const NAME_LIMIT: u32 = 510;

enum Named {
    Name(String),
    Number(u16),
}

fn read_name(name: User<u16>, len: u32) -> Result<Named, NtStatus> {
    if name.address() < 0x1_0000 {
        return Ok(Named::Number(name.address() as u16));
    }
    if len > NAME_LIMIT {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let mut bytes = vec![0; len as usize];
    copy_in(name.address(), &mut bytes)?;
    let text = from_utf16_bytes(&bytes)?;
    let text = text.trim_end_matches('\0');
    let number = text
        .strip_prefix('#')
        .and_then(|number| number.parse().ok());
    Ok(number.map_or_else(|| Named::Name(text.to_owned()), Named::Number))
}

pub(super) fn add(name: User<u16>, len: u32, to: User<u16>, _flags: u32) -> Reply {
    let atom = match read_name(name, len)? {
        Named::Number(number) => number,
        Named::Name(name) => Session::current().atoms.add(&name)?,
    };
    to.write(atom)?;
    DONE
}

pub(super) fn add_plain(name: User<u16>, len: u32, to: User<u16>) -> Reply {
    add(name, len, to, 0)
}

pub(super) fn find(name: User<u16>, len: u32, to: User<u16>) -> Reply {
    let atom = match read_name(name, len)? {
        Named::Number(number) => number,
        Named::Name(name) => Session::current()
            .atoms
            .find(&name)
            .ok_or(NtStatus::OBJECT_NAME_NOT_FOUND)?,
    };
    to.write(atom)?;
    DONE
}

pub(super) fn delete(atom: u16) -> Reply {
    Session::current().atoms.release(atom)?;
    DONE
}

pub(super) fn query(atom: u16, class: u32, to: User<u16>, len: u32, returned: User<u32>) -> Reply {
    const BASIC: u32 = 0;
    const NAME_AT: usize = 3;
    if class != BASIC {
        return Err(NtStatus::INVALID_INFO_CLASS);
    }
    if atom == 0 {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let known = if is_number(atom) {
        Atom {
            name: format!("#{atom}"),
            references: 1,
        }
    } else {
        Session::current()
            .atoms
            .get(atom)
            .ok_or(NtStatus::INVALID_HANDLE)?
    };
    let Atom { name, references } = known;
    let units: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let name_len = (units.len() - 1) * 2;
    let needed = (NAME_AT + units.len()) * 2;
    if let Some(returned) = returned.given() {
        returned.write(needed as u32)?;
    }
    if needed > len as usize {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    to.write_all(&[references as u16, 0, name_len as u16])?;
    to.at(NAME_AT).write_all(&units)?;
    DONE
}
