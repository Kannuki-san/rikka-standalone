use std::collections::{BTreeMap, BTreeSet};

use crate::declaration::Declaration;

/// Everything the registry declares, by the names of the C headers.
#[derive(Debug, Default)]
pub struct Registry {
    pub types: BTreeMap<String, Type>,
    pub commands: BTreeMap<String, Command>,
    pub constants: BTreeMap<String, Constant>,
    pub blocks: Vec<Block>,
    pub(crate) aliases: BTreeMap<String, String>,
}

impl Registry {
    /// The current name of what `name` stands for.
    #[must_use]
    pub fn current<'a>(&'a self, name: &'a str) -> &'a str {
        let mut name = name;
        while let Some(current) = self.aliases.get(name) {
            name = current;
        }
        name
    }

    /// Every other name something has, with its current one.
    pub fn aliases(&self) -> impl Iterator<Item = (&str, &str)> {
        let names = self.aliases.keys();
        names.map(|name| (name.as_str(), self.current(name)))
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Type> {
        self.types.get(self.current(name))
    }
}

#[derive(Clone, Debug)]
pub enum Type {
    /// A number, or something of the platform that is only pointed at.
    Base(Option<String>),
    /// A name for a pointer.
    Address,
    Handle(Handle),
    Enumeration(Enumeration),
    Flags(Flags),
    Record(Record),
    Function(FunctionPointer),
}

#[derive(Clone, Debug)]
pub struct Handle {
    /// Whether calls are dispatched by it, which makes it an address.
    pub dispatches: bool,
    pub object_type: String,
}

#[derive(Clone, Debug, Default)]
pub struct Enumeration {
    pub is_flags: bool,
    pub values: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    pub name: String,
    pub value: i64,
    pub origin: Origin,
}

/// Where a value was declared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    Definition,
    Require { block: usize, require: usize },
}

#[derive(Clone, Debug)]
pub struct Flags {
    pub is_wide: bool,
    pub bits: Option<String>,
}

/// A structure or union.
#[derive(Clone, Debug)]
pub struct Record {
    pub is_union: bool,
    /// The structures whose chains it may be part of.
    pub extends: Vec<String>,
    pub members: Vec<Member>,
}

impl Record {
    /// The structure type its first member has.
    #[must_use]
    pub fn tag(&self) -> Option<&str> {
        self.members.first()?.tag.as_deref()
    }

    #[must_use]
    pub fn has_chain(&self) -> bool {
        self.members.iter().any(Member::is_chain)
    }
}

/// A member of a structure or a parameter of a command.
#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    pub declaration: Declaration,
    pub is_optional: bool,
    /// Whether what it holds is only sometimes looked at.
    pub is_conditional: bool,
    /// What tells how many elements a pointer leads to, one entry per level.
    pub lengths: Vec<String>,
    pub tag: Option<String>,
    /// The member that says which part of a union counts.
    pub selector: Option<String>,
    /// The values of the selector this part of a union counts for.
    pub selections: Vec<String>,
    /// The member that tells what kind of object a number stands for.
    pub object_type: Option<String>,
}

impl Member {
    #[must_use]
    pub fn is_chain(&self) -> bool {
        self.name == "pNext"
    }
}

#[derive(Clone, Debug)]
pub struct FunctionPointer {
    pub result: Declaration,
    pub parameters: Vec<Member>,
}

#[derive(Clone, Debug)]
pub struct Command {
    pub result: String,
    pub parameters: Vec<Member>,
    pub successes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Constant {
    pub kind: String,
    pub value: String,
}

/// A version of Vulkan or an extension.
#[derive(Clone, Debug)]
pub struct Block {
    pub name: String,
    /// The version it declares, for one that is no extension.
    pub version: Option<(u32, u32)>,
    pub is_supported: bool,
    pub platform: Option<String>,
    pub promoted_to: Option<String>,
    pub requires: Vec<Require>,
    /// What this block replaces.
    pub replaced: BTreeSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Require {
    pub depends: Option<String>,
    pub types: Vec<String>,
    pub commands: Vec<String>,
}
