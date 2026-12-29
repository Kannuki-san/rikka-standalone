use std::collections::HashMap;

use super::types::raw_value;
use super::{Likeness, Scribe};
use crate::code::Code;
use crate::declaration::Pointer;
use crate::error::Result;
use crate::model::{Member, Record, Type};
use crate::names::{member_name, pointee_name, type_name};

const WORD: u32 = 32;

/// Where a member that is only some bits wide lies.
#[derive(Clone, Copy)]
struct Bits {
    word: usize,
    shift: u32,
    width: u32,
}

pub(super) fn emit(
    scribe: &Scribe<'_>,
    code: &mut Code,
    name: &str,
    record: &Record,
) -> Result<()> {
    let short = type_name(name);
    let borrows = scribe.borrows(name);
    let generics = if borrows { "<'a>" } else { "" };
    let elided = if borrows { "<'_>" } else { "" };
    if record.is_union {
        code.line(format!("#[doc(alias = {name:?})]"));
        code.line("#[repr(C)]");
        code.line("#[derive(Clone, Copy)]");
        code.open(format!("pub union {short}{generics} {{"));
        for member in &record.members {
            let ty = scribe.stored(&member.declaration, "'a")?;
            code.line(format!("pub {}: {ty},", member_name(&member.name)));
        }
        if borrows {
            code.line("pub _marker: PhantomData<&'a ()>,");
        }
        code.close("}");
        code.line(format!("union_record!({short}{elided}, {short:?});"));
        return Ok(());
    }

    let derives = match scribe.likeness(name) {
        Likeness::None => "Clone, Copy, Debug",
        Likeness::Partial => "Clone, Copy, Debug, PartialEq",
        Likeness::Full => "Clone, Copy, Debug, PartialEq, Eq, Hash",
    };
    let bits = place_bits(&record.members);
    code.line(format!("#[doc(alias = {name:?})]"));
    code.line("#[repr(C)]");
    code.line(format!("#[derive({derives})]"));
    code.open(format!("pub struct {short}{generics} {{"));
    for (at, member) in record.members.iter().enumerate() {
        match bits.get(&at) {
            Some(bits) if bits.shift == 0 => {
                code.line(format!("pub bits_{}: u32,", bits.word));
            }
            Some(_) => {}
            None => {
                let ty = scribe.stored(&member.declaration, "'a")?;
                code.line(format!("pub {}: {ty},", member_name(&member.name)));
            }
        }
    }
    if borrows {
        code.line("pub _marker: PhantomData<&'a ()>,");
    }
    code.close("}");

    let tag = record.tag();
    let tag = tag.map(|tag| raw_value(scribe, "VkStructureType", tag));
    let tag = tag.transpose()?;
    match tag {
        Some(tag) => code.line(format!("tagged_record!({short}{elided}, {tag});")),
        None => code.line(format!("record!({short}{elided});")),
    };
    for root in &record.extends {
        let root = scribe.registry.current(root);
        if scribe.selected.types.contains(root) {
            let root_elided = if scribe.borrows(root) { "<'_>" } else { "" };
            code.line(format!(
                "unsafe impl Extends<{}{root_elided}> for {short}{elided} {{}}",
                type_name(root)
            ));
        }
    }

    code.open(format!("impl{generics} {short}{generics} {{"));
    if tag.is_some() && record.has_chain() {
        code.line("/// Chains `next` to this, and what already follows it behind.");
        code.line("///");
        code.line("/// The end of the chain `next` heads is changed, so nothing else may use it.");
        code.open("pub fn push_next<T: Extends<Self>>(mut self, next: &'a mut T) -> Self {");
        code.line("self.p_next = unsafe { chain::prepend(self.p_next, next) };");
        code.line("self");
        code.close("}");
    }
    for (at, member) in record.members.iter().enumerate() {
        match bits.get(&at) {
            Some(bits) => bits_setter(scribe, code, member, *bits)?,
            None => setter(scribe, code, record, member)?,
        }
    }
    if name.contains("Features") && name.starts_with("VkPhysicalDevice") {
        missing(code, record);
    }
    code.close("}");
    Ok(())
}

fn place_bits(members: &[Member]) -> HashMap<usize, Bits> {
    let mut placed = HashMap::new();
    let mut words = 0;
    let mut used = WORD;
    for (at, member) in members.iter().enumerate() {
        let Some(width) = member.declaration.bits else {
            used = WORD;
            continue;
        };
        if used + width > WORD {
            words += 1;
            used = 0;
        }
        let bits = Bits {
            word: words - 1,
            shift: used,
            width,
        };
        placed.insert(at, bits);
        used += width;
    }
    placed
}

fn bits_setter(scribe: &Scribe<'_>, code: &mut Code, member: &Member, bits: Bits) -> Result<()> {
    let Bits { word, shift, width } = bits;
    let name = member_name(&member.name);
    let base = &member.declaration.base;
    let (ty, raw) = match scribe.registry.get(base) {
        Some(Type::Enumeration(_) | Type::Flags(_)) => {
            (scribe.named(base, "'a")?, "value.as_raw() as u32")
        }
        _ if width == 1 => ("bool".to_owned(), "value as u32"),
        _ => ("u32".to_owned(), "value"),
    };
    let mask = match width {
        WORD => u32::MAX,
        width => (1 << width) - 1,
    };
    code.open(format!(
        "pub const fn {name}(mut self, value: {ty}) -> Self {{"
    ));
    code.line(format!(
        "self.bits_{word} = (self.bits_{word} & !({mask:#x} << {shift})) | (({raw} & {mask:#x}) << {shift});"
    ));
    code.line("self");
    code.close("}");
    Ok(())
}

fn setter(scribe: &Scribe<'_>, code: &mut Code, record: &Record, member: &Member) -> Result<()> {
    if member.tag.is_some() || member.name == "sType" || member.is_chain() {
        return Ok(());
    }
    let declaration = &member.declaration;
    let field = member_name(&member.name);
    let base = declaration.base.as_str();
    let counted = record
        .members
        .iter()
        .filter(|other| other.lengths.first() == Some(&member.name));
    let mut counted = counted.peekable();
    if counted.peek().is_some()
        && !counted.all(|other| {
            other.declaration.arrays.is_empty() && (other.is_optional || other.is_conditional)
        })
    {
        return Ok(());
    }

    if !declaration.arrays.is_empty() && base == "char" {
        code.open(format!("pub fn {field}(&self) -> &CStr {{"));
        code.line(format!("text(&self.{field})"));
        code.close("}");
        return Ok(());
    }
    if !declaration.arrays.is_empty()
        && let Some(count) = member.lengths.first()
        && record.members.iter().any(|other| other.name == *count)
    {
        let element = scribe.named(base, "'a")?;
        let count = member_name(count);
        code.open(format!("pub fn {field}(&self) -> &[{element}] {{"));
        code.line(format!("&self.{field}[..self.{count} as usize]"));
        code.close("}");
        return Ok(());
    }
    if declaration.pointers.is_empty() {
        let (ty, value) = match Scribe::is_bool(base) && declaration.arrays.is_empty() {
            true => ("bool".to_owned(), "Bool32::from_bool(value)"),
            false => (scribe.stored(declaration, "'a")?, "value"),
        };
        code.open(format!(
            "pub const fn {field}(mut self, value: {ty}) -> Self {{"
        ));
        code.line(format!("self.{field} = {value};"));
        code.line("self");
        code.close("}");
        return Ok(());
    }
    pointer_setter(scribe, code, record, member)
}

fn pointer_setter(
    scribe: &Scribe<'_>,
    code: &mut Code,
    record: &Record,
    member: &Member,
) -> Result<()> {
    let declaration = &member.declaration;
    let base = declaration.base.as_str();
    let field = member_name(&member.name);
    let mut name = pointee_name(&member.name);
    let is_doubled = record
        .members
        .iter()
        .any(|other| other.name != member.name && pointee_name(&other.name) == name);
    if is_doubled && declaration.pointers.len() == 2 {
        name.push_str("_ptrs");
    }
    let is_mutable = declaration.pointers[0] == Pointer::Mutable;
    let (borrow, get) = match is_mutable {
        true => ("&'a mut", "as_mut_ptr"),
        false => ("&'a", "as_ptr"),
    };
    let element = match base {
        "void" => "u8".to_owned(),
        base => scribe.named(base, "'a")?,
    };
    let length = member.lengths.first().map(String::as_str);
    if length == Some("null-terminated") {
        code.open(format!(
            "pub const fn {name}(mut self, value: &'a CStr) -> Self {{"
        ));
        code.line(format!("self.{field} = value.as_ptr();"));
        code.line("self");
        code.close("}");
        return Ok(());
    }
    let Some(length) = length else {
        let (ty, value) = match scribe.is_opaque(base) || declaration.pointers.len() > 1 {
            true => (scribe.stored(declaration, "'a")?, "value".to_owned()),
            false => (format!("{borrow} {element}"), "value".to_owned()),
        };
        code.open(format!(
            "pub const fn {name}(mut self, value: {ty}) -> Self {{"
        ));
        code.line(format!("self.{field} = {value};"));
        code.line("self");
        code.close("}");
        return Ok(());
    };
    let slice = match (declaration.pointers.len(), base) {
        (2, "char") => "*const c_char".to_owned(),
        (2, _) => format!("&'a {element}"),
        _ => element,
    };
    code.open(format!(
        "pub const fn {name}(mut self, value: {borrow} [{slice}]) -> Self {{"
    ));
    let count = record.members.iter().find(|other| other.name == length);
    if let Some(count) = count {
        let ty = scribe.stored(&count.declaration, "'a")?;
        let count = member_name(&count.name);
        code.line(format!("self.{count} = value.len() as {ty};"));
    } else if length == "codeSize / 4" {
        code.line("self.code_size = size_of_val(value);");
    }
    code.line(format!("self.{field} = value.{get}().cast();"));
    code.line("self");
    code.close("}");
    Ok(())
}

fn missing(code: &mut Code, record: &Record) {
    let features = record.members.iter().filter(|member| {
        Scribe::is_bool(&member.declaration.base) && member.declaration.is_plain()
    });
    let features: Vec<&Member> = features.collect();
    if features.is_empty() {
        return;
    }
    code.line("/// The features turned on here that `offered` lacks.");
    code.open("pub fn missing_from(&self, offered: &Self) -> impl Iterator<Item = &'static str> {");
    code.open("missing([");
    for feature in features {
        let field = member_name(&feature.name);
        code.line(format!(
            "({:?}, self.{field}, offered.{field}),",
            feature.name
        ));
    }
    code.close("])");
    code.close("}");
}
