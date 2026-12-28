mod vulkan;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};
use rikka_xml::Element;

use crate::{host, web};

const VULKAN: &str =
    "https://raw.githubusercontent.com/KhronosGroup/Vulkan-Headers/v1.4.363/registry/vk.xml";
const OPENGL: &str = "https://raw.githubusercontent.com/KhronosGroup/OpenGL-Registry/1cdd228e34966dd6b95bd203e9f84faba0f371a1/xml/gl.xml";

const VULKAN_COMMANDS: &str = "crates/nt/rikka-nt-vulkan-registry/src/commands.rs";
const VULKAN_STRUCTURES: &str = "crates/nt/rikka-nt-vulkan-registry/src/structures.rs";
const OPENGL_TABLE: &str = "crates/nt/rikka-nt-opengl/src/commands.rs";

#[derive(Clone, Debug, Default)]
struct Shape {
    count: usize,
    floats: u32,
    longs: u32,
}

fn add_parameter(shape: &mut Shape, parameter: &Element<'_>, is_long: impl Fn(&str) -> bool) {
    const FLOATS: [&str; 6] = [
        "float", "double", "GLfloat", "GLdouble", "GLclampf", "GLclampd",
    ];
    let text = parameter.text();
    let kind = parameter
        .children()
        .find(|child| matches!(child.name(), "type" | "ptype"))
        .map(|kind| kind.text().into_owned())
        .unwrap_or_default();
    let bit = 1 << shape.count;
    shape.count += 1;
    if !text.contains('*') && !text.contains('[') {
        if FLOATS.contains(&kind.as_str()) {
            shape.floats |= bit;
        }
        if is_long(&kind) {
            shape.longs |= bit;
        }
    }
}

fn is_for(element: &Element<'_>, api: &str) -> bool {
    element
        .attribute("api")
        .is_none_or(|apis| apis.split(',').any(|known| known == api))
}

fn shapes(
    registry: &Element<'_>,
    api: &str,
    is_long: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, Shape>> {
    let mut shapes = BTreeMap::new();
    let mut aliases = Vec::new();
    let commands = registry
        .children_named("commands")
        .flat_map(|group| group.children_named("command"))
        .filter(|command| is_for(command, api));
    for command in commands {
        if let (Some(name), Some(alias)) = (command.attribute("name"), command.attribute("alias")) {
            aliases.push((name.to_owned(), alias.to_owned()));
            continue;
        }
        let name = command
            .children_named("proto")
            .flat_map(|proto| proto.children_named("name"))
            .next()
            .context("command without a name")?
            .text()
            .into_owned();
        let mut shape = Shape::default();
        for parameter in command.children_named("param") {
            if is_for(parameter, api) {
                add_parameter(&mut shape, parameter, &is_long);
            }
        }
        shapes.insert(name, shape);
    }
    for (name, alias) in aliases {
        let shape = shapes
            .get(&alias)
            .with_context(|| format!("{name} stands for the unknown {alias}"))?;
        shapes.insert(name, shape.clone());
    }
    Ok(shapes)
}

fn required<'a>(
    registry: &'a Element<'_>,
    is_usable: impl Fn(&Element<'_>) -> bool,
) -> BTreeSet<String> {
    let features = registry.children_named("feature");
    let extensions = registry
        .children_named("extensions")
        .flat_map(|group| group.children_named("extension"));
    features
        .chain(extensions)
        .filter(|part| is_usable(part))
        .flat_map(|part: &'a Element<'_>| part.children_named("require"))
        .flat_map(|part| part.children_named("command"))
        .filter_map(|command| Some(command.attribute("name")?.to_owned()))
        .collect()
}

fn table(shapes: &BTreeMap<String, Shape>, needed: &BTreeSet<String>) -> Result<String> {
    let known: Vec<_> = shapes
        .iter()
        .filter(|(name, _)| needed.contains(*name))
        .collect();
    let mut text = String::from("//! Written by `cargo xtask graphics-commands`.\n\n");
    text.push_str("use crate::host::{Command, command};\n\n");
    writeln!(
        text,
        "pub(crate) const COMMANDS: [Command; {}] = [",
        known.len()
    )?;
    for (name, shape) in known {
        let Shape {
            count,
            floats,
            longs,
        } = shape;
        writeln!(
            text,
            "    command(\"{name}\", {count}, {floats:#x}, {longs:#x}, 0x0),"
        )?;
    }
    text.push_str("];\n");
    Ok(text)
}

fn supports(part: &Element<'_>, apis: &[&str]) -> bool {
    let of = |attribute: &str, separator: char| {
        part.attribute(attribute)
            .map(|known| known.split(separator).any(|known| apis.contains(&known)))
    };
    of("supported", '|')
        .or_else(|| of("supported", ','))
        .or_else(|| of("api", ','))
        .unwrap_or(false)
}

fn opengl() -> Result<String> {
    const LONGS: [&str; 7] = [
        "GLdouble",
        "GLclampd",
        "GLint64",
        "GLuint64",
        "GLint64EXT",
        "GLuint64EXT",
        "GLvdpauSurfaceNV",
    ];
    let text = web::text(OPENGL)?;
    let registry = rikka_xml::parse(&text)?;
    let shapes = shapes(&registry, "gl", |kind| LONGS.contains(&kind))?;
    let needed = required(&registry, |part| supports(part, &["gl", "glcore"]));
    table(&shapes, &needed)
}

pub(crate) fn refresh(workspace: &Path) -> Result<()> {
    let vulkan = vulkan::tables(&web::text(VULKAN)?)?;
    for (target, table) in [
        (VULKAN_COMMANDS, vulkan.commands),
        (VULKAN_STRUCTURES, vulkan.structures),
        (OPENGL_TABLE, opengl()?),
    ] {
        let path = workspace.join(target);
        host::write(&path, table)?;
        println!("wrote {}", path.display());
    }
    Ok(())
}
