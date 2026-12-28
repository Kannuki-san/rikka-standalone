use std::collections::HashMap;

use crate::read::{array, u32_at};
use crate::{Error, Result};

const COUNT_AT: usize = 12;
const ENTRIES_AT: usize = 16;
const ENTRY_LEN: usize = 24;

/// The map of `apisetschema.dll` from the names of interfaces, such as
/// `api-ms-win-crt-heap-l1-1-0`, to the libraries that have them.
#[derive(Clone, Debug)]
pub struct ApiSets(HashMap<String, String>);

fn text(bytes: &[u8], offset_at: usize, len: u32) -> Result<String> {
    let start = u32_at(bytes, offset_at)? as usize;
    let units = (0..len as usize / 2)
        .map(|index| array(bytes, start + index * 2).map(u16::from_le_bytes))
        .collect::<Result<Vec<_>>>()?;
    Ok(String::from_utf16_lossy(&units))
}

impl ApiSets {
    /// Reads the section `.apiset`, in the form Windows 10 and 11 have.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        const VERSION: u32 = 6;
        if u32_at(bytes, 0)? != VERSION {
            return Err(Error::Truncated);
        }
        let first = u32_at(bytes, ENTRIES_AT)? as usize;
        let mut hosts = HashMap::new();
        for index in 0..u32_at(bytes, COUNT_AT)? as usize {
            let entry = first + index * ENTRY_LEN;
            if u32_at(bytes, entry + 20)? == 0 {
                continue;
            }
            let value = u32_at(bytes, entry + 16)? as usize;
            let host = text(bytes, value + 12, u32_at(bytes, value + 16)?)?;
            if !host.is_empty() {
                let interface = text(bytes, entry + 4, u32_at(bytes, entry + 12)?)?;
                hosts.insert(interface.to_ascii_lowercase(), host);
            }
        }
        Ok(Self(hosts))
    }

    /// Whether a library's name is that of an interface.
    #[must_use]
    pub fn is_interface(library: &str) -> bool {
        let begins = |with: &str| {
            library
                .get(..with.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(with))
        };
        begins("api-") || begins("ext-")
    }

    /// The library behind an interface, whose last number does not count, if
    /// this Windows has one.
    #[must_use]
    pub fn host(&self, interface: &str) -> Option<&str> {
        let name = interface
            .rsplit_once('.')
            .map_or(interface, |(name, _)| name);
        let (wanted, _) = name.rsplit_once('-')?;
        self.0.get(&wanted.to_ascii_lowercase()).map(String::as_str)
    }
}
