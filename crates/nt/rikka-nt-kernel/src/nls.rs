use std::collections::HashMap;
use std::fs::File;
use std::os::fd::AsFd;
use std::path::PathBuf;

use rikka_nt_abi::NtStatus;
use rikka_nt_abi::layout::peb;
use rikka_nt_shared::Mutex;

use crate::cpu::User;
use crate::memory::{AddressSpace, Kind, Placement, Protect, Source, View};
use crate::preferences::{Language, preferences};
use crate::registry::Registry;
use crate::text::from_utf16_bytes;
use crate::volume::Volume;
use crate::{Error, Result};

const SETTINGS: &str = "\\REGISTRY\\MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Nls";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Table {
    Locale,
    Case,
    Sorting,
    CodePage(u16),
    Normalization(u32),
}

impl Table {
    fn path(self) -> Option<String> {
        let file = match self {
            Self::Sorting => {
                return Some("Windows\\Globalization\\Sorting\\SortDefault.nls".into());
            }
            Self::Locale => "locale.nls".to_owned(),
            Self::Case => "l_intl.nls".to_owned(),
            Self::CodePage(page) => format!("C_{page:03}.NLS"),
            Self::Normalization(1) => "normnfc.nls".to_owned(),
            Self::Normalization(2) => "normnfd.nls".to_owned(),
            Self::Normalization(5) => "normnfkc.nls".to_owned(),
            Self::Normalization(6) => "normnfkd.nls".to_owned(),
            Self::Normalization(13) => "normidna.nls".to_owned(),
            Self::Normalization(_) => return None,
        };
        Some(format!("Windows\\System32\\{file}"))
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Mapping {
    pub(crate) address: u64,
    pub(crate) len: u64,
}

#[derive(Debug)]
pub(crate) struct Nls {
    language: Language,
    mapped: Mutex<HashMap<Table, Mapping>>,
}

impl Language {
    fn installed(registry: &Registry) -> Result<Self> {
        let setting = |key: &str, name: &'static str, radix: u32| -> Result<u32> {
            let value = registry
                .open(None, &format!("{SETTINGS}\\{key}"))?
                .value(name)
                .ok_or(Error::Setting(name))?;
            let digits = from_utf16_bytes(&value.data)?;
            u32::from_str_radix(digits.trim_end_matches('\0'), radix)
                .map_err(|_| Error::Setting(name))
        };
        let code_page = |name: &'static str| -> Result<u16> {
            u16::try_from(setting("CodePage", name, 10)?).map_err(|_| Error::Setting(name))
        };
        Ok(Self {
            locale: setting("Language", "InstallLanguage", 16)?,
            ansi: code_page("ACP")?,
            oem: code_page("OEMCP")?,
        })
    }
}

impl Nls {
    pub(crate) fn new(registry: &Registry, is_for_session: bool) -> Result<Self> {
        let chosen = preferences().language.filter(|_| !is_for_session);
        let language = match chosen {
            Some(language) => language,
            None => Language::installed(registry)?,
        };
        Ok(Self {
            language,
            mapped: Mutex::default(),
        })
    }

    pub(crate) fn default_locale(&self) -> u32 {
        self.language.locale
    }

    pub(crate) fn code_page(&self) -> u16 {
        self.language.ansi
    }

    pub(crate) fn files_of_letters(&self, volume: &Volume) -> [PathBuf; 3] {
        let Language { ansi, oem, .. } = self.language;
        let tables = [Table::CodePage(ansi), Table::CodePage(oem), Table::Case];
        tables.map(|table| {
            let path = volume.resolve(&table.path().unwrap_or_default());
            volume.layers().actual(&path).into_owned()
        })
    }

    pub(crate) fn map(
        &self,
        memory: &AddressSpace,
        volume: &Volume,
        table: Table,
    ) -> Result<Mapping> {
        let mut mapped = self.mapped.lock();
        if let Some(&mapping) = mapped.get(&table) {
            return Ok(mapping);
        }
        let path = table.path().ok_or(NtStatus::OBJECT_NAME_NOT_FOUND)?;
        let path = volume.resolve(&path);
        let read = |source| Error::Read {
            path: path.clone(),
            source,
        };
        let file = File::open(volume.layers().actual(&path)).map_err(read)?;
        let len = file.metadata().map_err(read)?.len();
        let view = View {
            range: 0..(len as usize).next_multiple_of(0x1000),
            protect: Protect::READ_ONLY,
        };
        let source = Source {
            file: file.as_fd(),
            path: Some(&path),
            offset: 0,
        };
        let range = memory.map(
            len as usize,
            Placement::ANYWHERE,
            Kind::Mapped,
            source,
            Protect::READ_ONLY,
            &[view],
        )?;
        let mapping = Mapping {
            address: range.start as u64,
            len,
        };
        mapped.insert(table, mapping);
        Ok(mapping)
    }

    pub(crate) fn describe(
        &self,
        memory: &AddressSpace,
        volume: &Volume,
        block: u64,
    ) -> Result<()> {
        for (offset, table) in [
            (
                peb::ANSI_CODE_PAGE_DATA,
                Table::CodePage(self.language.ansi),
            ),
            (peb::OEM_CODE_PAGE_DATA, Table::CodePage(self.language.oem)),
            (peb::CASE_TABLE_DATA, Table::Case),
        ] {
            let mapping = self.map(memory, volume, table)?;
            User::new(block + offset as u64).write(mapping.address)?;
        }
        for (offset, page) in [
            (peb::ACTIVE_CODE_PAGE, self.language.ansi),
            (peb::OEM_CODE_PAGE, self.language.oem),
        ] {
            User::new(block + offset as u64).write(page)?;
        }
        Ok(())
    }
}
