use std::collections::BTreeMap;

use super::Scribe;
use crate::code::Code;
use crate::declaration::Pointer;
use crate::error::{Error, Result};
use crate::model::{Command, Member, Type};
use crate::names::{member_name, method_name, pointee_name};

/// The commands whose methods are written by hand, for they answer in ways of
/// their own.
const BY_HAND: [&str; 14] = [
    "vkAcquireNextImage2KHR",
    "vkAcquireNextImageKHR",
    "vkCmdBuildAccelerationStructuresIndirectKHR",
    "vkCmdBuildAccelerationStructuresKHR",
    "vkCreateComputePipelines",
    "vkCreateDevice",
    "vkCreateGraphicsPipelines",
    "vkCreateInstance",
    "vkCreateRayTracingPipelinesKHR",
    "vkCreateShadersEXT",
    "vkGetDeviceProcAddr",
    "vkGetFenceStatus",
    "vkGetInstanceProcAddr",
    "vkGetQueryPoolResults",
];

const PRESENT: &str = "vkQueuePresentKHR";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Entry,
    Instance,
    Device,
    Replaced,
}

impl Level {
    fn of(name: &str, command: &Command) -> Self {
        if name == "vkGetDeviceProcAddr" {
            return Self::Instance;
        }
        let first = command.parameters.first();
        match first.map(|first| first.declaration.base.as_str()) {
            Some("VkInstance" | "VkPhysicalDevice") => Self::Instance,
            Some("VkDevice" | "VkQueue" | "VkCommandBuffer") => Self::Device,
            _ => Self::Entry,
        }
    }

    fn table(self) -> &'static str {
        match self {
            Self::Entry => "EntryCommands",
            Self::Instance => "InstanceCommands",
            Self::Device => "DeviceCommands",
            Self::Replaced => "ReplacedCommands",
        }
    }

    fn owner(self) -> &'static str {
        match self {
            Self::Entry => "Entry",
            Self::Instance => "Instance",
            Self::Device => "Device",
            Self::Replaced => "Replaced",
        }
    }
}

/// The types of the pointers to commands, and the tables and methods. Replaced
/// commands of instances have only their type, for layers that answer them.
pub(super) fn emit(scribe: &Scribe<'_>) -> Result<(String, String)> {
    let mut levels: BTreeMap<Level, BTreeMap<String, &str>> = BTreeMap::new();
    let current = scribe.selected.commands.iter().map(|name| (name, false));
    let replaced = scribe.selected.replaced.iter().map(|name| (name, true));
    let mut pointers = Code::default();
    for (name, is_replaced) in current.chain(replaced) {
        let command = &scribe.registry.commands[name];
        let level = match (Level::of(name, command), is_replaced) {
            (Level::Device, true) => Level::Replaced,
            (_, true) => {
                pointer(scribe, &mut pointers, name)?;
                continue;
            }
            (level, false) => level,
        };
        let method = method_name(name);
        let clash = levels.entry(level).or_default().insert(method, name);
        if let Some(first) = clash {
            return Err(Error::Clash {
                name: method_name(name),
                first: first.to_owned(),
                second: name.clone(),
            });
        }
    }

    let mut code = Code::default();
    for (level, commands) in &levels {
        for name in commands.values() {
            pointer(scribe, &mut pointers, name)?;
        }
        table(scribe, &mut code, *level, commands)?;
        code.open(format!("impl crate::{} {{", level.owner()));
        for (method, name) in commands {
            if BY_HAND.contains(name) || *name == PRESENT {
                continue;
            }
            Method::plan(scribe, name)?.write(&mut code, method, name);
        }
        code.close("}");
    }
    Ok((pointers.finish(), code.finish()))
}

fn pointer(scribe: &Scribe<'_>, code: &mut Code, name: &str) -> Result<()> {
    let command = &scribe.registry.commands[name];
    let signature = scribe.signature(&command.result, &command.parameters)?;
    code.line(format!(
        "pub type PFN_{name} = unsafe extern \"system\" fn{signature};"
    ));
    Ok(())
}

fn table(
    scribe: &Scribe<'_>,
    code: &mut Code,
    level: Level,
    commands: &BTreeMap<String, &str>,
) -> Result<()> {
    code.line("#[derive(Clone, Copy, Debug)]");
    code.open(format!("pub struct {} {{", level.table()));
    for (method, name) in commands {
        code.line(format!("pub {method}: PFN_{name},"));
    }
    code.close("}");
    code.open(format!("impl {} {{", level.table()));
    code.line("/// Asks `find` for every command, under its current name and then under the");
    code.line("/// others it has had; those it does not know abort when called.");
    code.open("pub fn load(mut find: impl FnMut(&'static CStr) -> *const c_void) -> Self {");
    code.open("Self {");
    let mut aliases: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (alias, current) in scribe.registry.aliases() {
        aliases.entry(current).or_default().push(alias);
    }
    for (method, name) in commands {
        let command = &scribe.registry.commands[*name];
        let ignored = command.parameters.iter().map(|parameter| {
            let ty = scribe.passed(&parameter.declaration, "'_")?;
            Ok(format!("_: {ty}"))
        });
        let ignored = ignored.collect::<Result<Vec<_>>>()?.join(", ");
        let result = match command.result.as_str() {
            "void" => String::new(),
            "VkResult" => " -> vk::Result".to_owned(),
            result => format!(" -> {}", scribe.named(result, "'_")?),
        };
        code.open(format!("{method}: {{"));
        code.line(format!(
            "unsafe extern \"system\" fn absent({ignored}){result} {{ not_loaded({name:?}) }}"
        ));
        code.line(match aliases.get(name) {
            Some(others) => {
                let others: String = others.iter().map(|other| format!(", c{other:?}")).collect();
                format!("let found = any_of(&mut find, &[c{name:?}{others}]);")
            }
            None => format!("let found = find(c{name:?});"),
        });
        code.line(format!(
            "if found.is_null() {{ absent }} else {{ unsafe {{ transmute::<*const c_void, PFN_{name}>(found) }} }}"
        ));
        code.close("},");
    }
    code.close("}");
    code.close("}");
    code.close("}");
    Ok(())
}

/// How the results of a command come back.
#[derive(Clone, Debug)]
enum Output {
    /// One value the command writes.
    Value { ty: String },
    /// As many values as the expression says.
    Array { ty: String, count: String },
}

/// A list whose length the command tells when asked without room.
#[derive(Clone, Debug)]
struct Listing {
    element: String,
    count: String,
    has_chain: bool,
}

#[derive(Debug, Default)]
struct Method {
    parameters: Vec<String>,
    checks: Vec<String>,
    arguments: Vec<String>,
    outputs: Vec<Output>,
    listing: Option<Listing>,
    result: Option<String>,
    is_fallible: bool,
}

impl Method {
    fn plan(scribe: &Scribe<'_>, name: &str) -> Result<Self> {
        let command = &scribe.registry.commands[name];
        let mut method = Self {
            is_fallible: command.result == "VkResult",
            ..Self::default()
        };
        if !method.is_fallible && command.result != "void" {
            method.result = Some(match Scribe::is_bool(&command.result) {
                true => "bool".to_owned(),
                false => scribe.named(&command.result, "'static")?,
            });
        }
        for (at, parameter) in command.parameters.iter().enumerate() {
            let is_handle = matches!(
                parameter.declaration.base.as_str(),
                "VkDevice" | "VkInstance"
            );
            if at == 0 && is_handle {
                method.arguments.push("self.handle".to_owned());
            } else {
                method.parameter(scribe, name, &command.parameters, parameter)?;
            }
        }
        Ok(method)
    }

    fn parameter(
        &mut self,
        scribe: &Scribe<'_>,
        command: &str,
        all: &[Member],
        parameter: &Member,
    ) -> Result<()> {
        let refused = |reason| Error::Command {
            command: command.to_owned(),
            reason,
        };
        let declaration = &parameter.declaration;
        let base = declaration.base.as_str();
        let name = member_name(&parameter.name);
        if base == "VkAllocationCallbacks" {
            self.arguments.push("null()".to_owned());
            return Ok(());
        }
        if !declaration.arrays.is_empty() {
            let ty = scribe.stored(declaration, "'_")?;
            self.parameters.push(format!("{name}: &{ty}"));
            self.arguments.push(name);
            return Ok(());
        }
        let is_input_array = |other: &&Member| {
            other.lengths.first() == Some(&parameter.name)
                && other.declaration.pointers.first() == Some(&Pointer::Constant)
        };
        if declaration.pointers.is_empty() {
            let counted = all.iter().find(is_input_array);
            if let Some(slice) = counted {
                let slice = pointee_name(&slice.name);
                self.arguments.push(format!("{slice}.len() as _"));
            } else if Scribe::is_bool(base) {
                self.parameters.push(format!("{name}: bool"));
                self.arguments.push(format!("Bool32::from_bool({name})"));
            } else {
                let ty = scribe.stored(declaration, "'_")?;
                self.parameters.push(format!("{name}: {ty}"));
                self.arguments.push(name);
            }
            return Ok(());
        }

        let short = pointee_name(&parameter.name);
        let length = parameter.lengths.first().map(String::as_str);
        let element = match (base, length) {
            ("void", Some(_)) => "u8".to_owned(),
            ("char", _) => "c_char".to_owned(),
            (base, _) => scribe.named(base, "'_")?,
        };
        if declaration.pointers[0] == Pointer::Constant {
            if declaration.pointers.len() > 1 {
                return Err(refused("pointers to pointers need a method by hand"));
            }
            match length {
                Some("null-terminated") if parameter.is_optional => {
                    self.parameters.push(format!("{short}: Option<&CStr>"));
                    self.arguments
                        .push(format!("{short}.map_or(null(), CStr::as_ptr)"));
                }
                Some("null-terminated") => {
                    self.parameters.push(format!("{short}: &CStr"));
                    self.arguments.push(format!("{short}.as_ptr()"));
                }
                Some(length) => {
                    self.check_length(all, parameter, length, &short);
                    self.parameters.push(format!("{short}: &[{element}]"));
                    self.arguments.push(match parameter.is_optional {
                        true => format!("optional({short}).cast()"),
                        false => format!("{short}.as_ptr().cast()"),
                    });
                }
                None if scribe.is_opaque(base) => {
                    let ty = scribe.stored(declaration, "'_")?;
                    self.parameters.push(format!("{name}: {ty}"));
                    self.arguments.push(name);
                }
                None if parameter.is_optional && !command.starts_with("vkCmdCopy") => {
                    self.parameters.push(format!("{short}: Option<&{element}>"));
                    self.arguments
                        .push(format!("{short}.map_or(null(), from_ref)"));
                }
                None => {
                    self.parameters.push(format!("{short}: &{element}"));
                    self.arguments.push(short);
                }
            }
            return Ok(());
        }
        self.output(scribe, all, parameter, element, refused)
    }

    fn check_length(&mut self, all: &[Member], parameter: &Member, length: &str, short: &str) {
        let mut sharing = all.iter().filter(|other| {
            other.lengths.first().is_some_and(|other| other == length)
                && other.declaration.pointers.first() == Some(&Pointer::Constant)
        });
        let first = sharing.next();
        if let Some(first) = first.filter(|first| first.name != parameter.name) {
            let first = pointee_name(&first.name);
            let optional = match parameter.is_optional {
                true => format!("{short}.is_empty() || "),
                false => String::new(),
            };
            self.checks.push(format!(
                "assert!({optional}{first}.len() == {short}.len());"
            ));
        }
    }

    fn output(
        &mut self,
        scribe: &Scribe<'_>,
        all: &[Member],
        parameter: &Member,
        element: String,
        refused: impl Fn(&'static str) -> Error,
    ) -> Result<()> {
        let declaration = &parameter.declaration;
        let base = declaration.base.as_str();
        let has_chain = matches!(
            scribe.registry.get(base),
            Some(Type::Record(record)) if record.has_chain()
        );
        let counts = all
            .iter()
            .find(|other| other.lengths.first() == Some(&parameter.name));
        if counts.is_some() {
            self.arguments.push("count".to_owned());
            return Ok(());
        }
        let owned = element.replace("'_", "'static");
        let Some(length) = parameter.lengths.first() else {
            if declaration.pointers.len() == 1 && scribe.is_opaque(base) {
                let ty = scribe.stored(declaration, "'_")?;
                let name = member_name(&parameter.name);
                self.parameters.push(format!("{name}: {ty}"));
                self.arguments.push(name);
            } else if has_chain {
                let short = pointee_name(&parameter.name);
                self.parameters.push(format!("{short}: &mut {element}"));
                self.arguments.push(short);
            } else {
                let ty = match declaration.pointers.len() {
                    1 => owned,
                    _ => format!("*mut {owned}"),
                };
                self.arguments
                    .push(format!("&raw mut output_{}", self.outputs.len()));
                self.outputs.push(Output::Value { ty });
            }
            return Ok(());
        };
        if let Some((input, member)) = length.split_once("->") {
            let count = format!("{}.{} as usize", pointee_name(input), member_name(member));
            self.array(owned, count);
            return Ok(());
        }
        let counter = all.iter().find(|other| other.name == *length);
        let counter = counter.ok_or_else(|| refused("nothing tells how much it writes"))?;
        if !counter.declaration.pointers.is_empty() {
            if self.listing.is_some() {
                return Err(refused("it lists more than one thing"));
            }
            self.arguments.push("data.cast()".to_owned());
            self.listing = Some(Listing {
                element: owned,
                count: scribe.named(&counter.declaration.base, "'_")?,
                has_chain,
            });
            return Ok(());
        }
        let slice = all.iter().find(|other| {
            other.lengths.first() == Some(length)
                && other.declaration.pointers.first() == Some(&Pointer::Constant)
        });
        let count = match slice {
            Some(slice) => format!("{}.len()", pointee_name(&slice.name)),
            None => format!("{} as usize", member_name(length)),
        };
        self.array(owned, count);
        Ok(())
    }

    fn array(&mut self, ty: String, count: String) {
        self.arguments
            .push(format!("output_{}.as_mut_ptr().cast()", self.outputs.len()));
        self.outputs.push(Output::Array { ty, count });
    }

    fn answer(&self) -> String {
        let types = self.outputs.iter().map(|output| match output {
            Output::Value { ty, .. } if ty == "Bool32" => "bool".to_owned(),
            Output::Value { ty } => ty.clone(),
            Output::Array { ty, .. } => format!("Vec<{ty}>"),
        });
        let types: Vec<_> = types.chain(self.result.clone()).collect();
        match types.as_slice() {
            [] => "()".to_owned(),
            [one] => one.clone(),
            many => format!("({})", many.join(", ")),
        }
    }

    fn write(&self, code: &mut Code, method: &str, name: &str) {
        let call = format!("(self.commands.{method})({})", self.arguments.join(", "));
        if let Some(listing) = &self.listing {
            self.write_listing(code, method, name, listing, &call);
            return;
        }
        let answer = self.answer();
        let answer = match (self.is_fallible, answer.as_str()) {
            (true, _) => format!(" -> Result<{answer}>"),
            (false, "()") => String::new(),
            (false, _) => format!(" -> {answer}"),
        };
        self.head(code, method, name, &answer);
        for check in &self.checks {
            code.line(check);
        }
        for (at, output) in self.outputs.iter().enumerate() {
            code.line(match output {
                Output::Value { ty } if ty.starts_with("*mut") => {
                    format!("let mut output_{at}: {ty} = null_mut();")
                }
                Output::Value { ty } => format!("let mut output_{at} = <{ty}>::default();"),
                Output::Array { ty, count } => {
                    format!("let mut output_{at} = vec![<{ty}>::default(); {count}];")
                }
            });
        }
        let outputs = self
            .outputs
            .iter()
            .enumerate()
            .map(|(at, output)| match output {
                Output::Value { ty } if ty == "Bool32" => format!("output_{at}.get()"),
                _ => format!("output_{at}"),
            });
        let outputs: Vec<_> = outputs.collect();
        let outputs = match outputs.as_slice() {
            [one] => one.clone(),
            many => format!("({})", many.join(", ")),
        };
        match (self.is_fallible, &self.result, self.outputs.is_empty()) {
            (true, _, true) => {
                code.line(format!("unsafe {{ {call} }}.ok()"));
            }
            (true, _, false) => {
                code.line(format!("unsafe {{ {call} }}.ok()?;"));
                code.line(format!("Ok({outputs})"));
            }
            (false, Some(result), _) => {
                let get = if result == "bool" { ".get()" } else { "" };
                code.line(format!("unsafe {{ {call} }}{get}"));
            }
            (false, None, true) => {
                code.line(format!("unsafe {{ {call} }}"));
            }
            (false, None, false) => {
                code.line(format!("unsafe {{ {call} }};"));
                code.line(outputs);
            }
        }
        code.close("}");
    }

    fn head(&self, code: &mut Code, method: &str, name: &str, answer: &str) {
        let parameters = self
            .parameters
            .iter()
            .map(|parameter| format!(", {parameter}"));
        let parameters: String = parameters.collect();
        code.line("#[inline]");
        code.line(format!("#[doc(alias = {name:?})]"));
        code.open(format!(
            "pub unsafe fn {method}(&self{parameters}){answer} {{"
        ));
    }

    fn write_listing(
        &self,
        code: &mut Code,
        method: &str,
        name: &str,
        listing: &Listing,
        call: &str,
    ) {
        let Listing {
            element,
            count,
            has_chain,
        } = listing;
        let (helper, list, length) = match self.is_fallible {
            true => (
                "list",
                format!(" -> Result<Vec<{element}>>"),
                " -> Result<usize>",
            ),
            false => ("gather", format!(" -> Vec<{element}>"), " -> usize"),
        };
        let closure = |element: &str| {
            format!("|count: *mut {count}, data: *mut {element}| unsafe {{ {call} }}")
        };
        self.head(code, method, name, &list);
        code.line(format!("listing::{helper}({})", closure(element)));
        code.close("}");
        if *has_chain || element == "u8" {
            let parameters = self.parameters.iter().map(|one| format!(", {one}"));
            let parameters: String = parameters.collect();
            let element = element.replace("'static", "'_");
            code.line(format!("/// How much [`Self::{method}`] lists."));
            code.open(format!(
                "pub unsafe fn {method}_len(&self{parameters}){length} {{"
            ));
            code.line(format!("listing::{helper}_len({})", closure(&element)));
            code.close("}");
            code.line(format!(
                "/// [`Self::{method}`] into room of the caller, and how much it filled."
            ));
            code.open(format!(
                "pub unsafe fn {method}_into(&self{parameters}, room: &mut [{element}]){length} {{"
            ));
            code.line(format!(
                "listing::{helper}_into(room, {})",
                closure(&element)
            ));
            code.close("}");
        }
    }
}
