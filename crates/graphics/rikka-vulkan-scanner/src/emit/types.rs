use super::{Scribe, constant_name, records};
use crate::code::Code;
use crate::error::{Error, Result};
use crate::model::{Constant, Enumeration, Flags, FunctionPointer, Handle, Type};
use crate::names;

pub(super) fn emit(scribe: &Scribe<'_>) -> Result<String> {
    let mut code = Code::default();
    constants(scribe, &mut code)?;
    extensions(scribe, &mut code);
    for name in &scribe.selected.types {
        let Some(declared) = scribe.registry.get(name) else {
            continue;
        };
        match declared {
            Type::Base(Some(to)) if !Scribe::is_bool(name) => {
                let to = scribe.named(to, "'_")?;
                code.line(format!("pub type {} = {to};", names::type_name(name)));
            }
            Type::Base(_) | Type::Address => {}
            Type::Handle(declared) => handle(scribe, &mut code, name, declared)?,
            Type::Enumeration(declared) if !declared.is_flags => {
                enumeration(scribe, &mut code, name, declared);
            }
            Type::Enumeration(_) => {}
            Type::Flags(declared) => flags(scribe, &mut code, name, declared),
            Type::Record(record) => records::emit(scribe, &mut code, name, record)?,
            Type::Function(function) => callback(scribe, &mut code, name, function)?,
        }
    }
    Ok(code.finish())
}

fn constants(scribe: &Scribe<'_>, code: &mut Code) -> Result<()> {
    for (name, constant) in &scribe.registry.constants {
        let is_named_by_blocks = name.ends_with("_EXTENSION_NAME")
            || name.ends_with("_SPEC_VERSION")
            || constant.value.starts_with('"')
            || matches!(name.as_str(), "VK_TRUE" | "VK_FALSE");
        if is_named_by_blocks || constant.value.starts_with("VK_") {
            continue;
        }
        let Some((ty, value)) = literal(constant) else {
            continue;
        };
        code.line(format!(
            "pub const {}: {ty} = {value};",
            constant_name(name)
        ));
    }
    Ok(())
}

fn literal(constant: &Constant) -> Option<(&'static str, String)> {
    let ty = match constant.kind.as_str() {
        "float" => "f32",
        "uint64_t" => "u64",
        _ => "u32",
    };
    let value = constant.value.trim_matches(['(', ')']);
    if let Some(inverted) = value.strip_prefix('~') {
        let number = inverted.trim_end_matches(['U', 'L']);
        return Some((ty, format!("!{number}")));
    }
    let value = match value.starts_with("0x") {
        true => value,
        false => value.trim_end_matches(['f', 'F', 'U', 'L']),
    };
    let is_number = value.starts_with(|first: char| first.is_ascii_digit());
    is_number.then(|| (ty, value.to_owned()))
}

fn extensions(scribe: &Scribe<'_>, code: &mut Code) {
    code.open("extensions! {");
    for name in &scribe.selected.extensions {
        code.line(format!("{} = c{name:?},", names::extension_name(name)));
    }
    code.close("}");
}

fn handle(scribe: &Scribe<'_>, code: &mut Code, name: &str, handle: &Handle) -> Result<()> {
    let object_type = raw_value(scribe, "VkObjectType", &handle.object_type)?;
    let kind = match handle.dispatches {
        true => "dispatched_handle",
        false => "handle",
    };
    let short = names::type_name(name);
    code.line(format!("{kind}!({short}, {name:?}, {object_type});"));
    Ok(())
}

pub(super) fn raw_value(scribe: &Scribe<'_>, enumeration: &str, name: &str) -> Result<i64> {
    let Some(Type::Enumeration(enumeration)) = scribe.registry.get(enumeration) else {
        return Err(Error::Unknown(enumeration.to_owned()));
    };
    let name = scribe.registry.current(name);
    let mut values = enumeration.values.iter();
    values
        .find(|value| value.name == name)
        .map(|value| value.value)
        .ok_or_else(|| Error::Unknown(name.to_owned()))
}

fn enumeration(scribe: &Scribe<'_>, code: &mut Code, name: &str, enumeration: &Enumeration) {
    code.open("enumeration! {");
    code.line(format!("{}, {name:?}", names::type_name(name)));
    for value in scribe.selected.values(&enumeration.values) {
        let short = names::value_name(name, &value.name, false);
        let raw = match name.starts_with("StdVideo") && value.value == 0x7FFF_FFFF {
            true => i64::from(i32::MAX),
            false => value.value,
        };
        code.line(format!("{short} = {raw}"));
    }
    code.close("}");
}

fn flags(scribe: &Scribe<'_>, code: &mut Code, name: &str, flags: &Flags) {
    let width = match flags.is_wide {
        true => "u64",
        false => "u32",
    };
    code.open("flags! {");
    code.line(format!("{}: {width}, {name:?}", names::type_name(name)));
    let bits = flags.bits.as_deref();
    let bits = bits.map(|bits| (scribe.registry.current(bits), scribe.registry.get(bits)));
    if let Some((bits, Some(Type::Enumeration(enumeration)))) = bits {
        for value in scribe.selected.values(&enumeration.values) {
            let short = names::value_name(bits, &value.name, true);
            code.line(format!("{short} = {:#x}", value.value.cast_unsigned()));
        }
    }
    code.close("}");
}

fn callback(
    scribe: &Scribe<'_>,
    code: &mut Code,
    name: &str,
    function: &FunctionPointer,
) -> Result<()> {
    let passed = function.parameters.iter().map(|parameter| {
        let ty = scribe.passed(&parameter.declaration, "'_")?;
        Ok(format!("{}: {ty}", names::member_name(&parameter.name)))
    });
    let passed = passed.collect::<Result<Vec<_>>>()?.join(", ");
    let result = &function.result;
    let result = match result.base == "void" && result.pointers.is_empty() {
        true => String::new(),
        false => format!(" -> {}", scribe.stored(result, "'_")?),
    };
    code.line(format!(
        "pub type {name} = Option<unsafe extern \"system\" fn({passed}){result}>;"
    ));
    Ok(())
}
