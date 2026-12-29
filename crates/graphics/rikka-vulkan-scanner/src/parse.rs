use std::collections::BTreeSet;

use rikka_xml::Element;

use crate::declaration::{Declaration, number};
use crate::error::{Error, Result};
use crate::model::{
    Block, Command, Constant, Enumeration, Flags, FunctionPointer, Handle, Member, Origin, Record,
    Registry, Require, Type, Value,
};

const EXTENSION_BASE: i64 = 1_000_000_000;
const EXTENSION_STRIDE: i64 = 1000;

pub(crate) fn read(registry: &mut Registry, text: &str) -> Result<()> {
    let root = rikka_xml::parse(text)?;
    for section in root.children().filter(|node| is_vulkan(node)) {
        match section.name() {
            "types" => types(registry, section)?,
            "enums" => enums(registry, section)?,
            "commands" => commands(registry, section)?,
            "feature" => {
                let version = required(section, "number")?;
                let (major, minor) = version.split_once('.').unwrap_or((&version, "0"));
                block(registry, section, Some((number(major)?, number(minor)?)))?;
            }
            "extensions" => {
                for node in section.children_named("extension") {
                    block(registry, node, None)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn is_vulkan(node: &Element<'_>) -> bool {
    node.attribute("api")
        .is_none_or(|apis| apis.split(',').any(|api| api != "vulkansc"))
}

fn is_true(node: &Element<'_>, attribute: &str) -> bool {
    node.attribute(attribute) == Some("true")
}

fn required(node: &Element<'_>, attribute: &'static str) -> Result<String> {
    let found = node.attribute(attribute).map(str::to_owned);
    found.ok_or_else(|| Error::Lacks {
        element: node.name().to_owned(),
        attribute,
    })
}

fn listed(node: &Element<'_>, attribute: &str) -> Vec<String> {
    let list = node.attribute(attribute).unwrap_or_default();
    let entries = list.split(',').filter(|entry| !entry.is_empty());
    entries.map(str::to_owned).collect()
}

fn child_text(node: &Element<'_>, name: &'static str) -> Result<String> {
    let found = node.children_named(name).next();
    let text = found.map(|child| child.text().into_owned());
    text.ok_or_else(|| Error::Lacks {
        element: node.name().to_owned(),
        attribute: name,
    })
}

fn types(registry: &mut Registry, section: &Element<'_>) -> Result<()> {
    for node in section
        .children_named("type")
        .filter(|node| is_vulkan(node))
    {
        let Some(category) = node.attribute("category") else {
            if let Some(name) = node.attribute("name") {
                registry.types.insert(name.to_owned(), Type::Base(None));
            }
            continue;
        };
        if let Some(alias) = node.attribute("alias") {
            let name = required(node, "name")?;
            registry.aliases.insert(name, alias.to_owned());
            continue;
        }
        let (name, declared) = match category {
            "basetype" => {
                let to = node.children_named("type").next();
                let to = to.map(|child| child.text().into_owned());
                let declared = match node.text().contains('*') {
                    true => Type::Address,
                    false => Type::Base(to),
                };
                (child_text(node, "name")?, declared)
            }
            "handle" => {
                let handle = Handle {
                    dispatches: child_text(node, "type")? == "VK_DEFINE_HANDLE",
                    object_type: required(node, "objtypeenum")?,
                };
                (child_text(node, "name")?, Type::Handle(handle))
            }
            "bitmask" => {
                let bits = node.attribute("requires").or(node.attribute("bitvalues"));
                let flags = Flags {
                    is_wide: child_text(node, "type")? == "VkFlags64",
                    bits: bits.map(str::to_owned),
                };
                (child_text(node, "name")?, Type::Flags(flags))
            }
            "enum" => {
                let name = required(node, "name")?;
                if registry.types.contains_key(&name) {
                    continue;
                }
                let is_flags = name.contains("FlagBits");
                let empty = Enumeration {
                    is_flags,
                    values: Vec::new(),
                };
                (name, Type::Enumeration(empty))
            }
            "struct" | "union" => {
                let members = members(node, "member")?;
                let record = Record {
                    is_union: category == "union",
                    extends: listed(node, "structextends"),
                    members,
                };
                (required(node, "name")?, Type::Record(record))
            }
            "funcpointer" => {
                let proto = node.children_named("proto").next();
                let proto = proto.ok_or_else(|| Error::Lacks {
                    element: "type".to_owned(),
                    attribute: "proto",
                })?;
                let (result, name) = Declaration::read(proto)?;
                let parameters = members(node, "param")?;
                let function = FunctionPointer { result, parameters };
                (name, Type::Function(function))
            }
            _ => continue,
        };
        registry.types.insert(name, declared);
    }
    Ok(())
}

fn members(node: &Element<'_>, tag: &str) -> Result<Vec<Member>> {
    let nodes = node.children_named(tag).filter(|node| is_vulkan(node));
    nodes.map(member).collect()
}

fn member(node: &Element<'_>) -> Result<Member> {
    let (declaration, name) = Declaration::read(node)?;
    Ok(Member {
        name,
        declaration,
        is_optional: node
            .attribute("optional")
            .is_some_and(|optional| optional.starts_with("true")),
        is_conditional: is_true(node, "noautovalidity"),
        lengths: match node.attribute("altlen") {
            Some(length) => vec![length.to_owned()],
            None => listed(node, "len"),
        },
        tag: node
            .attribute("values")
            .filter(|value| value.starts_with("VK_STRUCTURE_TYPE_"))
            .map(str::to_owned),
        selector: node.attribute("selector").map(str::to_owned),
        selections: listed(node, "selection"),
        object_type: node.attribute("objecttype").map(str::to_owned),
    })
}

fn integer(text: &str) -> Result<i64> {
    let parsed = match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).map(u64::cast_signed),
        None => text.parse(),
    };
    parsed.map_err(|_| Error::Number(text.to_owned()))
}

fn value(node: &Element<'_>, extension: Option<i64>) -> Result<Option<i64>> {
    if let Some(value) = node.attribute("value") {
        return integer(value).map(Some);
    }
    if let Some(bit) = node.attribute("bitpos") {
        return Ok(Some((1u64 << integer(bit)?).cast_signed()));
    }
    let Some(offset) = node.attribute("offset") else {
        return Ok(None);
    };
    let extension = match node.attribute("extnumber") {
        Some(given) => Some(integer(given)?),
        None => extension,
    };
    let extension = extension.ok_or_else(|| Error::Lacks {
        element: "enum".to_owned(),
        attribute: "extnumber",
    })?;
    let value = EXTENSION_BASE + (extension - 1) * EXTENSION_STRIDE + integer(offset)?;
    Ok(Some(match node.attribute("dir") {
        Some("-") => -value,
        _ => value,
    }))
}

fn enums(registry: &mut Registry, section: &Element<'_>) -> Result<()> {
    let nodes = section
        .children_named("enum")
        .filter(|node| is_vulkan(node));
    if section.attribute("type") == Some("constants") {
        for node in nodes {
            constant(registry, node)?;
        }
        return Ok(());
    }
    let mut values = Vec::new();
    for node in nodes {
        if let Some(value) = value(node, None)?.filter(|_| node.attribute("alias").is_none()) {
            values.push(Value {
                name: required(node, "name")?,
                value,
                origin: Origin::Definition,
            });
        }
    }
    let enumeration = Enumeration {
        is_flags: section.attribute("type") == Some("bitmask"),
        values,
    };
    let name = required(section, "name")?;
    registry.types.insert(name, Type::Enumeration(enumeration));
    Ok(())
}

fn constant(registry: &mut Registry, node: &Element<'_>) -> Result<()> {
    let name = required(node, "name")?;
    if let Some(alias) = node.attribute("alias") {
        registry.aliases.insert(name, alias.to_owned());
    } else if let Some(value) = node.attribute("value") {
        let constant = Constant {
            kind: node.attribute("type").unwrap_or("uint32_t").to_owned(),
            value: value.to_owned(),
        };
        registry.constants.insert(name, constant);
    }
    Ok(())
}

fn commands(registry: &mut Registry, section: &Element<'_>) -> Result<()> {
    for node in section
        .children_named("command")
        .filter(|node| is_vulkan(node))
    {
        if let Some(alias) = node.attribute("alias") {
            let name = required(node, "name")?;
            registry.aliases.insert(name, alias.to_owned());
            continue;
        }
        let proto = node.children_named("proto").next();
        let proto = proto.ok_or_else(|| Error::Lacks {
            element: "command".to_owned(),
            attribute: "proto",
        })?;
        let (result, name) = Declaration::read(proto)?;
        let command = Command {
            result: result.base,
            parameters: members(node, "param")?,
            successes: listed(node, "successcodes"),
        };
        registry.commands.insert(name, command);
    }
    Ok(())
}

fn block(
    registry: &mut Registry,
    section: &Element<'_>,
    version: Option<(u32, u32)>,
) -> Result<()> {
    let extension = match version {
        Some(_) => None,
        None => Some(integer(&required(section, "number")?)?),
    };
    let index = registry.blocks.len();
    let mut requires = Vec::new();
    let mut replaced = BTreeSet::new();
    let mut without_successor = Vec::new();
    for node in section.children().filter(|node| is_vulkan(node)) {
        match node.name() {
            "require" => {
                let origin = Origin::Require {
                    block: index,
                    require: requires.len(),
                };
                requires.push(require(registry, node, extension, origin)?);
            }
            "deprecate" => {
                for child in node.children() {
                    let Some(name) = child.attribute("name") else {
                        continue;
                    };
                    match child.attribute("supersededby") {
                        Some(_) => _ = replaced.insert(name.to_owned()),
                        None => without_successor.push(name.to_owned()),
                    }
                }
            }
            _ => {}
        }
    }
    let is_own = |name: &String| introduces(&requires, name);
    if version.is_some() || !without_successor.iter().any(is_own) {
        replaced.extend(without_successor);
    }
    registry.blocks.push(Block {
        name: required(section, "name")?,
        version,
        is_supported: version.is_some()
            || listed(section, "supported")
                .iter()
                .any(|api| api == "vulkan"),
        platform: section.attribute("platform").map(str::to_owned),
        promoted_to: section.attribute("promotedto").map(str::to_owned),
        requires,
        replaced,
    });
    Ok(())
}

/// Whether something is of an extension itself: one that calls its own
/// commands legacy has nothing to use in their place.
fn introduces(requires: &[Require], name: &str) -> bool {
    let mut names = requires
        .iter()
        .flat_map(|require| require.commands.iter().chain(&require.types));
    names.any(|own| own == name)
}

fn require(
    registry: &mut Registry,
    section: &Element<'_>,
    extension: Option<i64>,
    origin: Origin,
) -> Result<Require> {
    let mut require = Require {
        depends: section.attribute("depends").map(str::to_owned),
        ..Require::default()
    };
    for node in section.children().filter(|node| is_vulkan(node)) {
        match node.name() {
            "type" => require.types.push(required(node, "name")?),
            "command" => require.commands.push(required(node, "name")?),
            "enum" => match node.attribute("extends") {
                Some(extended) => extend(registry, node, extended, extension, origin)?,
                None => constant(registry, node)?,
            },
            _ => {}
        }
    }
    Ok(require)
}

fn extend(
    registry: &mut Registry,
    node: &Element<'_>,
    extended: &str,
    extension: Option<i64>,
    origin: Origin,
) -> Result<()> {
    let name = required(node, "name")?;
    if let Some(alias) = node.attribute("alias") {
        registry.aliases.insert(name, alias.to_owned());
        return Ok(());
    }
    let Some(value) = value(node, extension)? else {
        return Ok(());
    };
    let extended = registry.current(extended).to_owned();
    let Some(Type::Enumeration(enumeration)) = registry.types.get_mut(&extended) else {
        return Err(Error::Unknown(extended));
    };
    enumeration.values.push(Value {
        name,
        value,
        origin,
    });
    Ok(())
}
