mod commands;
mod records;
mod types;

use std::collections::BTreeMap;

use crate::declaration::{Declaration, Length, Pointer};
use crate::error::{Error, Result};
use crate::model::{Member, Registry, Type};
use crate::names;
use crate::selection::{Selected, Selection};

/// The source of the modules bindings consist of.
#[derive(Debug)]
pub struct Bindings {
    /// The types, constants and extensions.
    pub types: String,
    /// The tables of commands and the methods that call them.
    pub commands: String,
}

/// Writes bindings for what `selection` names.
///
/// # Errors
///
/// Fails when the selection names something the registry does not have, or a
/// command has a shape no method can be written for.
pub fn bindings(registry: &Registry, selection: &Selection<'_>) -> Result<Bindings> {
    let selected = Selected::of(registry, selection)?;
    let scribe = Scribe::new(registry, &selected);
    let (pointers, commands) = commands::emit(&scribe)?;
    Ok(Bindings {
        types: types::emit(&scribe)? + &pointers,
        commands,
    })
}

const NUMBERS: [(&str, &str); 14] = [
    ("char", "c_char"),
    ("double", "f64"),
    ("float", "f32"),
    ("int", "c_int"),
    ("int16_t", "i16"),
    ("int32_t", "i32"),
    ("int64_t", "i64"),
    ("int8_t", "i8"),
    ("size_t", "usize"),
    ("uint16_t", "u16"),
    ("uint32_t", "u32"),
    ("uint64_t", "u64"),
    ("uint8_t", "u8"),
    ("void", "c_void"),
];

const PLATFORM: [(&str, &str); 10] = [
    ("DWORD", "u32"),
    ("HANDLE", "isize"),
    ("HINSTANCE", "isize"),
    ("HMONITOR", "isize"),
    ("HWND", "isize"),
    ("LPCWSTR", "*const u16"),
    ("SECURITY_ATTRIBUTES", "c_void"),
    ("wl_display", "c_void"),
    ("wl_surface", "c_void"),
    ("AHardwareBuffer", "c_void"),
];

/// How alike two values of a type can be told to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Likeness {
    None,
    Partial,
    Full,
}

struct Scribe<'a> {
    registry: &'a Registry,
    selected: &'a Selected,
    borrowing: BTreeMap<&'a str, bool>,
}

impl<'a> Scribe<'a> {
    fn new(registry: &'a Registry, selected: &'a Selected) -> Self {
        let mut scribe = Self {
            registry,
            selected,
            borrowing: BTreeMap::new(),
        };
        for name in &selected.types {
            let borrows = scribe.finds_borrow(name);
            scribe.borrowing.insert(name, borrows);
        }
        scribe
    }

    fn finds_borrow(&self, name: &str) -> bool {
        match self.registry.get(name) {
            Some(Type::Record(record)) => record.members.iter().any(|member| {
                let declaration = &member.declaration;
                !declaration.pointers.is_empty() || self.finds_borrow(&declaration.base)
            }),
            _ => false,
        }
    }

    fn borrows(&self, name: &str) -> bool {
        let name = self.registry.current(name);
        self.borrowing.get(name).copied().unwrap_or_default()
    }

    fn likeness(&self, name: &str) -> Likeness {
        match self.registry.get(name) {
            Some(Type::Record(record)) if record.is_union => Likeness::None,
            Some(Type::Record(record)) => {
                let members = record.members.iter();
                let each = members.map(|member| match member.declaration.pointers.is_empty() {
                    true => self.likeness(&member.declaration.base),
                    false => Likeness::None,
                });
                each.min().unwrap_or(Likeness::Full)
            }
            Some(Type::Function(_)) => Likeness::None,
            _ if matches!(name, "float" | "double") => Likeness::Partial,
            _ => Likeness::Full,
        }
    }

    /// The type of a name, with `lifetime` where it borrows.
    fn named(&self, name: &str, lifetime: &str) -> Result<String> {
        let name = self.registry.current(name);
        if let Some((_, number)) = NUMBERS.iter().find(|(known, _)| *known == name) {
            return Ok((*number).to_owned());
        }
        if let Some((_, platform)) = PLATFORM.iter().find(|(known, _)| *known == name) {
            return Ok((*platform).to_owned());
        }
        match self.registry.get(name) {
            None | Some(Type::Base(None) | Type::Address) => Err(Error::Unknown(name.to_owned())),
            Some(Type::Function(_)) => Ok(name.to_owned()),
            Some(_) if self.borrows(name) => Ok(format!("{}<{lifetime}>", names::type_name(name))),
            Some(_) => Ok(names::type_name(name)),
        }
    }

    fn is_opaque(&self, name: &str) -> bool {
        matches!(self.registry.get(name), None | Some(Type::Base(None)))
            && !NUMBERS
                .iter()
                .any(|(known, _)| *known == name && name != "void")
    }

    fn is_bool(name: &str) -> bool {
        name == "VkBool32"
    }

    /// What something declared is stored as.
    fn stored(&self, declaration: &Declaration, lifetime: &str) -> Result<String> {
        let mut out = self.named(&declaration.base, lifetime)?;
        for pointer in declaration.pointers.iter().rev() {
            out = match pointer {
                Pointer::Constant => format!("*const {out}"),
                Pointer::Mutable => format!("*mut {out}"),
            };
        }
        for length in declaration.arrays.iter().rev() {
            out = format!("[{out}; {}]", self.length(length));
        }
        Ok(out)
    }

    /// What a parameter is passed as, where arrays decay to pointers.
    fn passed(&self, declaration: &Declaration, lifetime: &str) -> Result<String> {
        let stored = self.stored(declaration, lifetime)?;
        Ok(
            match (declaration.arrays.is_empty(), declaration.is_constant) {
                (true, _) => stored,
                (false, true) => format!("*const {stored}"),
                (false, false) => format!("*mut {stored}"),
            },
        )
    }

    fn length(&self, length: &Length) -> String {
        match length {
            Length::Number(number) => number.to_string(),
            Length::Constant(name) => {
                format!("{} as usize", constant_name(self.registry.current(name)))
            }
        }
    }

    fn signature(&self, result: &str, parameters: &[Member]) -> Result<String> {
        let passed = parameters.iter().map(|parameter| {
            let ty = self.passed(&parameter.declaration, "'_")?;
            Ok(format!("{}: {ty}", names::member_name(&parameter.name)))
        });
        let passed = passed.collect::<Result<Vec<_>>>()?.join(", ");
        Ok(match result {
            "void" => format!("({passed})"),
            result => format!("({passed}) -> {}", self.named(result, "'_")?),
        })
    }
}

fn constant_name(name: &str) -> String {
    let short = name.strip_prefix("VK_").unwrap_or(name);
    short.strip_prefix("STD_VIDEO_").unwrap_or(short).to_owned()
}
