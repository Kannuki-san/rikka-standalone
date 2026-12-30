use rikka_nt_abi::NtStatus;

use super::arguments::{DONE, Flag, Reply};
use crate::cpu::User;
use crate::nls::{Mapping, Table};
use crate::process::Process;
use crate::session::Session;

const SORTING: u32 = 9;
const CASE: u32 = 10;
const CODE_PAGE: u32 = 11;
const NORMALIZATION: u32 = 12;

fn map(table: Table) -> Result<Mapping, NtStatus> {
    let process = Process::current();
    process
        .nls
        .map(&process.memory, &Session::current().volume, table)
        .map_err(|error| {
            tracing::debug!(?table, "failed to map language table: {error}");
            NtStatus::OBJECT_NAME_NOT_FOUND
        })
}

pub(super) fn initialize(
    base: User<u64>,
    locale: User<u32>,
    casing_table_size: User<u64>,
) -> Reply {
    base.write(map(Table::Locale)?.address)?;
    locale.write(Process::current().nls.system_locale())?;
    if let Some(size) = casing_table_size.given() {
        size.write(map(Table::Case)?.len)?;
    }
    DONE
}

pub(super) fn section(
    kind: u32,
    data: u32,
    _context: u64,
    address: User<u64>,
    len: User<u32>,
) -> Reply {
    let table = match kind {
        SORTING => Table::Sorting,
        CASE => Table::Case,
        CODE_PAGE => {
            Table::CodePage(u16::try_from(data).map_err(|_| NtStatus::INVALID_PARAMETER_2)?)
        }
        NORMALIZATION => Table::Normalization(data),
        _ => return Err(NtStatus::INVALID_PARAMETER_1),
    };
    let mapping = map(table)?;
    address.write(mapping.address)?;
    if let Some(len) = len.given() {
        len.write(mapping.len as u32)?;
    }
    DONE
}

pub(super) fn is_language_committed() -> Reply {
    DONE
}

pub(super) fn interface_registry(_flags: u32, _len: User<u32>, _to: u64) -> Reply {
    Err(NtStatus::OBJECT_NAME_NOT_FOUND)
}

pub(super) fn default_locale(Flag(is_of_person): Flag, locale: User<u32>) -> Reply {
    let nls = &Process::current().nls;
    locale.write(if is_of_person {
        nls.person_locale()
    } else {
        nls.system_locale()
    })?;
    DONE
}

pub(super) fn default_language(language: User<u16>) -> Reply {
    language.write(Process::current().nls.person_locale() as u16)?;
    DONE
}
