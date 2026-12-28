use std::sync::OnceLock;

use rikka_nt_abi::{NtStatus, UnicodeString};

use super::arguments::{DONE, Reply};
use crate::cpu::User;
use crate::objects::read_text;
use crate::registry::Registry;
use crate::session::Session;
use crate::text::from_utf16_bytes;

const LARGEST: u32 = 0x80_0000;

struct Policy {
    name: String,
    kind: u32,
    data: Vec<u8>,
}

fn next(rest: &mut &[u8]) -> Option<Policy> {
    const HEADER_LEN: usize = 0x10;
    let short = |at: usize| Some(u16::from_le_bytes(rest.get(at..at + 2)?.try_into().ok()?));
    let [len, name_len, kind, data_len] = [short(0)?, short(2)?, short(4)?, short(6)?];
    let entry = rest.get(HEADER_LEN..len.into())?;
    let (name, entry) = entry.split_at_checked(name_len.into())?;
    let policy = Policy {
        name: from_utf16_bytes(name).ok()?,
        kind: kind.into(),
        data: entry.get(..data_len.into())?.to_vec(),
    };
    *rest = rest.get(len.into()..)?;
    Some(policy)
}

fn read(registry: &Registry) -> Vec<Policy> {
    const PATH: &str = "\\REGISTRY\\MACHINE\\SYSTEM\\CurrentControlSet\\Control\\ProductOptions";
    const HEADER_LEN: usize = 0x14;
    let options = registry.open(None, PATH).ok();
    let value = options.and_then(|options| options.value("ProductPolicy"));
    let bytes = value.map(|value| value.data).unwrap_or_default();
    let mut rest = bytes.get(HEADER_LEN..).unwrap_or_default();
    std::iter::from_fn(|| next(&mut rest)).collect()
}

fn policies() -> &'static [Policy] {
    static POLICIES: OnceLock<Vec<Policy>> = OnceLock::new();
    POLICIES.get_or_init(|| read(&Session::current().registry))
}

pub(super) fn query(
    name: User<UnicodeString>,
    kind: User<u32>,
    to: User<u8>,
    len: u32,
    returned: User<u32>,
) -> Reply {
    if len > LARGEST {
        return Err(NtStatus::NO_MEMORY);
    }
    if name.is_null() || returned.is_null() {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let name = read_text(name)?;
    if name.is_empty() {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let policy = policies()
        .iter()
        .find(|policy| policy.name.eq_ignore_ascii_case(&name))
        .ok_or(NtStatus::OBJECT_NAME_NOT_FOUND)?;
    if let Some(kind) = kind.given() {
        kind.write(policy.kind)?;
    }
    returned.write(policy.data.len() as u32)?;
    if (len as usize) < policy.data.len() {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    to.write_all(&policy.data)?;
    DONE
}
