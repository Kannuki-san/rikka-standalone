use super::is_for;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use anyhow::{Context, Result, bail};
use rikka_xml::{Content, Element};

const API: &str = "vulkan";
const PLATFORMS: [&str; 2] = ["win32", "provisional"];
const HEADER: &str = "//! Written by `cargo xtask graphics-commands`.\n\n";

pub(super) struct Tables {
    pub(super) commands: String,
    pub(super) structures: String,
}

#[derive(Clone, Copy)]
struct Size {
    len: u32,
    alignment: u32,
}

struct Declared<'a> {
    name: String,
    kind: String,
    is_const: bool,
    depth: usize,
    count: u32,
    bits: Option<u32>,
    element: &'a Element<'a>,
}

struct Structure<'a> {
    is_union: bool,
    members: Vec<Declared<'a>>,
}

struct Command<'a> {
    parameters: Vec<Declared<'a>>,
}

struct Registry<'a> {
    root: &'a Element<'a>,
    types: BTreeMap<String, &'a Element<'a>>,
    constants: HashMap<String, i64>,
}

fn is_usable(part: &Element<'_>) -> bool {
    let known = part.attribute("supported").or(part.attribute("api"));
    let is_supported = known.is_some_and(|known| known.split(',').any(|known| known == API));
    is_supported
        && part
            .attribute("platform")
            .is_none_or(|platform| PLATFORMS.contains(&platform))
}

fn name_of(element: &Element<'_>) -> Option<String> {
    if let Some(name) = element.attribute("name") {
        return Some(name.to_owned());
    }
    let declaration = element.children_named("proto").next().unwrap_or(element);
    let name = declaration.children_named("name").next()?;
    Some(name.text().into_owned())
}

fn number(text: &str) -> Option<i64> {
    let text = text.trim_end_matches(['U', 'L']);
    match text.strip_prefix("0x") {
        Some(digits) => i64::from_str_radix(digits, 16).ok(),
        None => text.parse().ok(),
    }
}

fn constants(root: &Element<'_>) -> HashMap<String, i64> {
    const FIRST: i64 = 1_000_000_000;
    const PER_EXTENSION: i64 = 1000;
    let mut found = HashMap::new();
    let mut aliases = Vec::new();
    let mut add = |constant: &Element<'_>, extension: Option<i64>| {
        let Some(name) = constant.attribute("name").map(str::to_owned) else {
            return;
        };
        if let Some(alias) = constant.attribute("alias") {
            aliases.push((name, alias.to_owned()));
            return;
        }
        let given = |attribute| constant.attribute(attribute).and_then(number);
        let extension = given("extnumber").or(extension);
        let value = given("value")
            .or_else(|| Some(1 << given("bitpos")?))
            .or_else(|| {
                let value = FIRST + (extension? - 1) * PER_EXTENSION + given("offset")?;
                Some(if constant.attribute("dir").is_some() {
                    -value
                } else {
                    value
                })
            });
        if let Some(value) = value {
            found.insert(name, value);
        }
    };
    for constant in root
        .children_named("enums")
        .flat_map(|group| group.children_named("enum"))
    {
        add(constant, None);
    }
    for part in parts(root) {
        let extension = part.attribute("number").and_then(number);
        for constant in part
            .children_named("require")
            .flat_map(|part| part.children_named("enum"))
        {
            add(constant, extension);
        }
    }
    for _ in 0..3 {
        for (name, alias) in &aliases {
            if let Some(value) = found.get(alias).copied() {
                found.insert(name.clone(), value);
            }
        }
    }
    found
}

fn parts<'a>(root: &'a Element<'a>) -> impl Iterator<Item = &'a Element<'a>> {
    let features = root.children_named("feature");
    let extensions = root
        .children_named("extensions")
        .flat_map(|group| group.children_named("extension"));
    features.chain(extensions)
}

fn required<'a>(root: &'a Element<'a>, sort: &'a str) -> BTreeSet<String> {
    parts(root)
        .filter(|part| is_usable(part))
        .flat_map(|part| part.children_named("require"))
        .flat_map(|part| part.children_named(sort))
        .filter_map(|found| Some(found.attribute("name")?.to_owned()))
        .collect()
}

impl<'a> Registry<'a> {
    fn new(root: &'a Element<'a>) -> Self {
        let types = root
            .children_named("types")
            .flat_map(|types| types.children_named("type"))
            .filter(|kind| is_for(kind, API))
            .filter_map(|kind| Some((name_of(kind)?, kind)))
            .collect();
        Self {
            root,
            types,
            constants: constants(root),
        }
    }

    fn canonical<'n>(&'n self, name: &'n str) -> &'n str {
        match self
            .types
            .get(name)
            .and_then(|kind| kind.attribute("alias"))
        {
            Some(alias) => self.canonical(alias),
            None => name,
        }
    }

    fn category(&self, name: &str) -> Option<&str> {
        self.types.get(name)?.attribute("category")
    }

    fn is_dispatched(&self, name: &str) -> bool {
        self.category(name) == Some("handle")
            && self.types[name]
                .children_named("type")
                .any(|child| child.text() == "VK_DEFINE_HANDLE")
    }

    fn is_wide_enumeration(&self, name: &str) -> bool {
        self.root
            .children_named("enums")
            .filter(|group| group.attribute("name") == Some(name))
            .any(|group| group.attribute("bitwidth") == Some("64"))
    }

    fn declared(&self, element: &'a Element<'a>) -> Result<Declared<'a>> {
        let (mut before, mut between, mut after) = (String::new(), String::new(), String::new());
        let (mut name, mut kind) = (None, None);
        for content in element.contents() {
            let text = match content {
                Content::Element(child) => match child.name() {
                    "type" => {
                        kind = Some(child.text().into_owned());
                        continue;
                    }
                    "name" => {
                        name = Some(child.text().into_owned());
                        continue;
                    }
                    "enum" => child.text().into_owned(),
                    _ => continue,
                },
                Content::Text(text) => text.to_owned(),
            };
            match (&kind, &name) {
                (None, _) => before.push_str(&text),
                (_, None) => between.push_str(&text),
                _ => after.push_str(&text),
            }
        }
        let after = after.trim();
        let mut count = 1;
        for len in after.split('[').skip(1) {
            let len = len.trim().trim_end_matches(']').trim();
            let known = number(len).or_else(|| self.constants.get(len).copied());
            count *= known.with_context(|| format!("unknown length {len}"))? as u32;
        }
        let kind = kind.context("declaration without a type")?;
        let is_array_parameter = element.name() == "param" && after.starts_with('[');
        Ok(Declared {
            name: name.context("declaration without a name")?,
            kind: self.canonical(&kind).to_owned(),
            is_const: before.contains("const"),
            depth: between.matches('*').count() + usize::from(is_array_parameter),
            count: if is_array_parameter { 1 } else { count },
            bits: after
                .strip_prefix(':')
                .and_then(|bits| bits.trim().parse().ok()),
            element,
        })
    }

    fn all_declared(&self, of: &'a Element<'a>, sort: &'a str) -> Result<Vec<Declared<'a>>> {
        of.children_named(sort)
            .filter(|element| is_for(element, API))
            .map(|element| self.declared(element))
            .collect()
    }

    fn structure(&self, name: &str) -> Result<Option<Structure<'a>>> {
        let is_union = match self.category(name) {
            Some("struct") => false,
            Some("union") => true,
            _ => return Ok(None),
        };
        Ok(Some(Structure {
            is_union,
            members: self.all_declared(self.types[name], "member")?,
        }))
    }

    fn same_size(&self, name: &str) -> Result<Option<Size>> {
        let plain = |len| {
            Some(Size {
                len,
                alignment: len,
            })
        };
        let known = match name {
            "char" | "int8_t" | "uint8_t" => plain(1),
            "int16_t" | "uint16_t" => plain(2),
            "float" | "int" | "int32_t" | "uint32_t" | "DWORD" => plain(4),
            "double" | "int64_t" | "uint64_t" => plain(8),
            _ if name.starts_with("StdVideo") => plain(4),
            _ => None,
        };
        if known.is_some() {
            return Ok(known);
        }
        let Some(category) = self.category(name) else {
            return Ok(None);
        };
        match category {
            "enum" => Ok(plain(if self.is_wide_enumeration(name) { 8 } else { 4 })),
            "bitmask" | "basetype" => {
                let mut behind = self.types[name].children_named("type");
                match behind.next() {
                    Some(behind) => self.same_size(&behind.text()),
                    None => Ok(None),
                }
            }
            "handle" if !self.is_dispatched(name) => Ok(plain(8)),
            "struct" | "union" => self.same_structure_size(name),
            _ => Ok(None),
        }
    }

    fn same_structure_size(&self, name: &str) -> Result<Option<Size>> {
        const UNIT_BITS: u32 = 32;
        let Some(structure) = self.structure(name)? else {
            return Ok(None);
        };
        let mut whole = Size {
            len: 0,
            alignment: 1,
        };
        let mut bits_left = 0;
        for member in &structure.members {
            if member.depth != 0 {
                return Ok(None);
            }
            let Some(Size { len, alignment }) = self.same_size(&member.kind)? else {
                return Ok(None);
            };
            if let Some(bits) = member.bits {
                if bits <= bits_left {
                    bits_left -= bits;
                    continue;
                }
                bits_left = UNIT_BITS - bits;
            } else {
                bits_left = 0;
            }
            whole.alignment = whole.alignment.max(alignment);
            if structure.is_union {
                whole.len = whole.len.max(len * member.count);
            } else {
                whole.len = whole.len.next_multiple_of(alignment) + len * member.count;
            }
        }
        whole.len = whole.len.next_multiple_of(whole.alignment);
        Ok(Some(whole))
    }

    fn differs(&self, kind: &str) -> Result<bool> {
        Ok(matches!(self.category(kind), Some("struct" | "union"))
            && self.same_size(kind)?.is_none()
            && self.simple_union(kind)?.is_none())
    }

    fn simple_union(&self, name: &str) -> Result<Option<&'static str>> {
        let Some(union) = self.structure(name)?.filter(|found| found.is_union) else {
            return Ok(None);
        };
        let mut has_number = false;
        for member in &union.members {
            match member.depth {
                0 if self.same_size(&member.kind)?.is_some() => has_number = true,
                1 if !self.differs(&member.kind)? => {}
                _ => return Ok(None),
            }
        }
        Ok(Some(if has_number { "LONG" } else { "WORD" }))
    }

    fn commands(&self) -> Result<BTreeMap<String, Command<'a>>> {
        let needed = required(self.root, "command");
        let all = || {
            self.root
                .children_named("commands")
                .flat_map(|group| group.children_named("command"))
                .filter(|command| is_for(command, API))
        };
        let by_name: HashMap<_, _> = all()
            .filter(|command| command.attribute("alias").is_none())
            .filter_map(|command| Some((name_of(command)?, command)))
            .collect();
        let mut found = BTreeMap::new();
        for command in all() {
            let name = name_of(command).context("command without a name")?;
            if !needed.contains(&name) {
                continue;
            }
            let real = match command.attribute("alias") {
                Some(alias) => by_name
                    .get(alias)
                    .with_context(|| format!("{name} stands for the unknown {alias}"))?,
                None => command,
            };
            let parameters = self.all_declared(real, "param")?;
            found.insert(name, Command { parameters });
        }
        Ok(found)
    }
}

struct Places {
    structures: BTreeMap<String, usize>,
    unions: BTreeMap<String, usize>,
}

impl Places {
    fn new(registry: &Registry<'_>, commands: &BTreeMap<String, Command<'_>>) -> Result<Self> {
        let mut pending: Vec<_> = required(registry.root, "type")
            .into_iter()
            .map(|name| registry.canonical(&name).to_owned())
            .collect();
        for command in commands.values() {
            pending.extend(command.parameters.iter().map(|one| one.kind.clone()));
        }
        let mut seen = BTreeSet::new();
        while let Some(name) = pending.pop() {
            if !registry.differs(&name)? || name == "VkAllocationCallbacks" {
                continue;
            }
            if let Some(structure) = registry.structure(&name)?
                && seen.insert(name)
            {
                pending.extend(structure.members.into_iter().map(|member| member.kind));
            }
        }
        let (unions, structures): (Vec<_>, Vec<_>) = seen
            .into_iter()
            .partition(|name| registry.category(name) == Some("union"));
        let placed = |names: Vec<String>| (0..).zip(names).map(|(at, name)| (name, at)).collect();
        Ok(Self {
            structures: placed(structures),
            unions: placed(unions),
        })
    }
}

struct Writer<'r, 'a> {
    registry: &'r Registry<'a>,
    places: Places,
}

impl Writer<'_, '_> {
    fn count(&self, declared: &Declared<'_>, siblings: &[Declared<'_>]) -> Result<String> {
        let Some(len) = declared.element.attribute("len") else {
            return Ok("Count::One".to_owned());
        };
        let first = len.split(',').next().unwrap_or(len);
        let place = |among: &[Declared<'_>], name: &str| {
            among
                .iter()
                .position(|one| one.name == name)
                .with_context(|| format!("unknown length {len} of {}", declared.name))
        };
        if let Some((through, member)) = first.split_once("->") {
            let at = place(siblings, through)?;
            let structure = self.registry.structure(&siblings[at].kind)?;
            let members = structure.context("length in what is no structure")?.members;
            return Ok(format!(
                "Count::Through({at}, {})",
                place(&members, member)?
            ));
        }
        if first == "1" {
            return Ok("Count::One".to_owned());
        }
        let at = place(siblings, first)?;
        Ok(if siblings[at].depth == 0 {
            format!("Count::Member({at})")
        } else {
            format!("Count::Behind({at})")
        })
    }

    fn to(
        &self,
        target: &str,
        declared: &Declared<'_>,
        siblings: &[Declared<'_>],
    ) -> Result<String> {
        let count = self.count(declared, siblings)?;
        let access = if declared.is_const { "Read" } else { "Write" };
        Ok(format!("Kind::To({target}, {count}, Access::{access})"))
    }

    fn kind(&self, declared: &Declared<'_>, siblings: &[Declared<'_>]) -> Result<String> {
        const WORDS: [&str; 6] = [
            "HANDLE",
            "HINSTANCE",
            "HMONITOR",
            "HWND",
            "LPCWSTR",
            "size_t",
        ];
        let kind = declared.kind.as_str();
        let registry = self.registry;
        let is_word = WORDS.contains(&kind) || registry.category(kind) == Some("funcpointer");
        let differs = registry.differs(kind)?;
        let structure = || {
            let place = self.places.structures.get(kind);
            place.with_context(|| format!("{kind} is in no table"))
        };
        match declared.depth {
            0 if registry.is_dispatched(kind) => Ok(format!("Kind::Objects({})", declared.count)),
            0 if is_word => Ok("WORD".to_owned()),
            0 if registry.category(kind) == Some("union") && differs => {
                let place = self.places.unions[kind];
                let selector = declared
                    .element
                    .attribute("selector")
                    .with_context(|| format!("nothing says what {kind} is"))?;
                let selector = siblings.iter().position(|one| one.name == selector);
                let selector = selector.context("unknown selector")?;
                Ok(format!("Kind::Choice({place}, {selector})"))
            }
            0 if differs => Ok(format!("Kind::Inline({})", structure()?)),
            0 => {
                if let Some(written) = registry.simple_union(kind)?
                    && registry.same_size(kind)?.is_none()
                {
                    return Ok(written.to_owned());
                }
                let size = registry
                    .same_size(kind)?
                    .with_context(|| format!("unknown size of {kind}"))?;
                Ok(match (size.len * declared.count, size.alignment) {
                    (4, 4) => "INT".to_owned(),
                    (8, 8) => "LONG".to_owned(),
                    (len, alignment) => format!("Kind::Plain({len}, {alignment})"),
                })
            }
            1 if kind == "VkAllocationCallbacks" => Ok("Kind::Ignored".to_owned()),
            1 if declared.name == "pNext" => Ok("Kind::Next".to_owned()),
            1 if registry.is_dispatched(kind) => self.to("Target::Objects", declared, siblings),
            1 if is_word => self.to("Target::Words", declared, siblings),
            1 if differs => self.to(
                &format!("Target::Structures({})", structure()?),
                declared,
                siblings,
            ),
            1 => Ok("WORD".to_owned()),
            2 if differs => self.to(
                &format!("Target::Addresses({})", structure()?),
                declared,
                siblings,
            ),
            2 => self.to("Target::Words", declared, siblings),
            _ => bail!("{} is an address of too many addresses", declared.name),
        }
    }

    fn kinds(&self, all: &[Declared<'_>]) -> Result<String> {
        let kinds: Vec<_> = all
            .iter()
            .map(|one| self.kind(one, all))
            .collect::<Result<_>>()?;
        Ok(kinds.join(", "))
    }

    fn structures(&self) -> Result<String> {
        let registry = self.registry;
        let mut text = HEADER.to_owned();
        text.push_str(
            "use crate::kind::{Access, Choice, Count, INT, Kind, LONG, Structure, Target, WORD};\n\n",
        );
        writeln!(
            text,
            "pub(crate) static STRUCTURES: [Structure; {}] = [",
            self.places.structures.len()
        )?;
        for name in self.places.structures.keys() {
            let structure = registry.structure(name)?.context("no structure")?;
            let sort = structure.members.iter().find_map(|member| {
                let value = member.element.attribute("values")?;
                (member.name == "sType").then(|| registry.constants.get(value))?
            });
            writeln!(
                text,
                "    Structure {{ name: \"{name}\", sort: {sort:?}, members: &[{}] }},",
                self.kinds(&structure.members)?
            )?;
        }
        writeln!(
            text,
            "];\n\npub(crate) static CHOICES: [Choice; {}] = [",
            self.places.unions.len()
        )?;
        for name in self.places.unions.keys() {
            let union = registry.structure(name)?.context("no union")?;
            let mut kinds = String::new();
            for member in &union.members {
                let selection = member.element.attribute("selection").unwrap_or_default();
                let selections: Vec<_> = selection
                    .split(',')
                    .filter_map(|name| registry.constants.get(name))
                    .collect();
                let kind = self.kind(member, &union.members)?;
                write!(kinds, "(&{selections:?}, {kind}), ")?;
            }
            writeln!(
                text,
                "    Choice {{ name: \"{name}\", kinds: &[{kinds}] }},"
            )?;
        }
        text.push_str("];\n");
        Ok(text)
    }

    fn commands(&self, commands: &BTreeMap<String, Command<'_>>) -> Result<String> {
        let mut text = HEADER.to_owned();
        text.push_str(
            "use crate::kind::{Access, Command, Count, INT, Kind, LONG, Target, WORD};\n\n",
        );
        text.push_str("/// The commands programs may call, by their names.\n");
        writeln!(
            text,
            "pub static COMMANDS: [Command; {}] = [",
            commands.len()
        )?;
        for (name, command) in commands {
            let floats = (0..)
                .zip(&command.parameters)
                .filter(|(_, one)| one.depth == 0 && one.kind == "float")
                .fold(0u32, |all, (at, _)| all | 1 << at);
            writeln!(
                text,
                "    Command {{ name: \"{name}\", floats: {floats:#x}, parameters: &[{}] }},",
                self.kinds(&command.parameters)?
            )?;
        }
        let mut extensions: Vec<_> = self
            .registry
            .root
            .children_named("extensions")
            .flat_map(|group| group.children_named("extension"))
            .filter(|extension| is_usable(extension))
            .filter_map(name_of)
            .collect();
        extensions.sort();
        writeln!(
            text,
            "];\n\n/// The extensions whose commands are among these.\npub static EXTENSIONS: [&str; {}] = [",
            extensions.len()
        )?;
        for extension in extensions {
            writeln!(text, "    \"{extension}\",")?;
        }
        text.push_str("];\n");
        Ok(text)
    }
}

pub(super) fn tables(text: &str) -> Result<Tables> {
    let root = rikka_xml::parse(text)?;
    let registry = Registry::new(&root);
    let commands = registry.commands()?;
    let writer = Writer {
        places: Places::new(&registry, &commands)?,
        registry: &registry,
    };
    Ok(Tables {
        commands: writer.commands(&commands)?,
        structures: writer.structures()?,
    })
}
