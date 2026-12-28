use rikka_nt_abi::NtStatus;

use super::packed::texts;
use super::providers::resolve;
use super::{half, strings, text};
use crate::registry::KeyValue;
use crate::session::Session;

mod question {
    pub(super) const CONTEXTS: u32 = 0x1_0002;
    pub(super) const CONTEXT: u32 = 0x1_0004;
    pub(super) const FUNCTIONS: u32 = 0x1_0202;
    pub(super) const FUNCTION: u32 = 0x1_0204;
    pub(super) const PROVIDERS: u32 = 0x1_0302;
    pub(super) const PROPERTY: u32 = 0x1_0401;
}

const CONFIGURATION: &str =
    "\\REGISTRY\\MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Cryptography\\Configuration";

struct Subject {
    table: &'static str,
    context: Option<String>,
    interface: u32,
    function: Option<String>,
    provider: Option<String>,
    property: Option<String>,
}

impl Subject {
    fn read(request: &[u8]) -> Result<Self, NtStatus> {
        const DOMAIN: u32 = 2;
        let number = |at| half(request, at).ok_or(NtStatus::INVALID_PARAMETER);
        Ok(Self {
            table: if number(0x08)? == DOMAIN {
                "Domain"
            } else {
                "Local"
            },
            context: text(request, 0x10)?,
            interface: number(0x18)?,
            function: text(request, 0x20)?,
            provider: text(request, 0x28)?,
            property: text(request, 0x30)?,
        })
    }

    fn table_path(&self) -> String {
        format!("{CONFIGURATION}\\{}", self.table)
    }

    fn path(&self) -> String {
        const DEFAULT: &str = "Default";
        let context = self.context.as_deref().unwrap_or(DEFAULT);
        let mut path = format!("{}\\{context}", self.table_path());
        if self.interface != 0 {
            path = format!("{path}\\{:08X}", self.interface);
        }
        if let Some(function) = &self.function {
            path = format!("{path}\\{function}");
        }
        path
    }

    fn value(&self, name: &str) -> Option<KeyValue> {
        let registry = &Session::current().registry;
        registry.open(None, &self.path()).ok()?.value(name)
    }

    fn list(&self, name: &str) -> Result<Vec<u8>, NtStatus> {
        let list = self.value(name).ok_or(NtStatus::NOT_FOUND)?;
        Ok(texts(&strings(&list.data)))
    }

    fn providers(&self) -> Result<Vec<u8>, NtStatus> {
        if let Ok(chosen) = self.list("Providers") {
            return Ok(chosen);
        }
        let found = resolve(self.interface, self.function.as_deref(), None);
        if found.is_empty() {
            return Err(NtStatus::NOT_FOUND);
        }
        let names = found.into_iter().map(|provider| provider.name);
        Ok(texts(&names.collect::<Vec<_>>()))
    }

    fn flags(&self) -> Result<Vec<u8>, NtStatus> {
        let mut flags = self.value("Flags").ok_or(NtStatus::NOT_FOUND)?.data;
        flags.resize(8, 0);
        Ok(flags)
    }
}

pub(super) fn answer(function: u32, request: &[u8]) -> Result<Vec<u8>, NtStatus> {
    let subject = Subject::read(request)?;
    match function {
        question::CONTEXTS => {
            let registry = &Session::current().registry;
            let contexts = registry.open(None, &subject.table_path())?;
            let contexts = contexts.subkey_names()?;
            Ok(texts(&contexts))
        }
        question::CONTEXT | question::FUNCTION => subject.flags(),
        question::FUNCTIONS => subject.list("Functions"),
        question::PROVIDERS => subject.providers(),
        question::PROPERTY => {
            let name = subject.property.as_ref().or(subject.provider.as_ref());
            let name = name.ok_or(NtStatus::INVALID_PARAMETER)?;
            let value = subject.value(name).ok_or(NtStatus::NOT_FOUND)?;
            Ok(value.data)
        }
        function => {
            tracing::debug!(function, "unknown cryptography configuration");
            Err(NtStatus::NOT_IMPLEMENTED)
        }
    }
}
