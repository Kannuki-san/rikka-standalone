use std::collections::{BTreeSet, HashSet};

use crate::declaration::{Declaration, Length};
use crate::depends;
use crate::error::{Error, Result};
use crate::model::{Block, Member, Origin, Registry, Type, Value};

/// What bindings are made for.
#[derive(Clone, Copy, Debug)]
pub struct Selection<'a> {
    pub version: (u32, u32),
    pub extensions: &'a [&'a str],
    /// Commands something selected has replaced that are needed all the same.
    pub replaced: &'a [&'a str],
}

/// The part of the registry a [`Selection`] names, closed over what it uses.
#[derive(Debug, Default)]
pub struct Selected {
    pub types: BTreeSet<String>,
    pub commands: BTreeSet<String>,
    /// The commands that are only here because the selection asks for them.
    pub replaced: BTreeSet<String>,
    pub constants: BTreeSet<String>,
    pub extensions: BTreeSet<String>,
    origins: HashSet<(usize, usize)>,
}

impl Selected {
    pub fn of(registry: &Registry, selection: &Selection<'_>) -> Result<Self> {
        let blocks = &registry.blocks;
        for name in selection.extensions {
            if !blocks.iter().any(|block| block.name == **name) {
                return Err(Error::Unknown((*name).to_owned()));
            }
        }
        let is_core = |block: &Block| {
            let version = block.version;
            version.is_some_and(|version| version <= selection.version)
                || block.name.starts_with("vulkan_video_")
        };
        let is_chosen =
            |block: &Block| is_core(block) || selection.extensions.contains(&block.name.as_str());
        let is_absorbed = |block: &Block| {
            let version = block.promoted_to.as_deref();
            let version = version.and_then(|to| blocks.iter().find(|block| block.name == to));
            version.is_some_and(is_core)
        };
        let holds = |name: &str| {
            let name = name.split("::").next().unwrap_or(name);
            let block = blocks.iter().find(|block| block.name == name);
            block.is_some_and(|block| is_chosen(block) || is_absorbed(block))
        };

        let mut selected = Self::default();
        let mut replaced = BTreeSet::new();
        let mut wanted = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            if !is_chosen(block) && !is_absorbed(block) {
                continue;
            }
            if is_chosen(block)
                && block.version.is_none()
                && !block.name.starts_with("vulkan_video_")
            {
                selected.extensions.insert(block.name.clone());
            }
            let names = block.replaced.iter();
            replaced.extend(names.map(|name| registry.current(name).to_owned()));
            for (at, require) in block.requires.iter().enumerate() {
                let is_wanted = match &require.depends {
                    Some(condition) => depends::is_met(condition, &holds)?,
                    None => is_chosen(block),
                };
                if !is_wanted {
                    continue;
                }
                selected.origins.insert((index, at));
                wanted.push(require);
            }
        }

        for name in selection.replaced {
            let name = registry.current(name);
            if !replaced.contains(name) {
                return Err(Error::Command {
                    command: name.to_owned(),
                    reason: "nothing selected has replaced it",
                });
            }
            selected.replaced.insert(name.to_owned());
        }
        for require in wanted {
            for name in &require.commands {
                let name = registry.current(name);
                if !replaced.contains(name) {
                    selected.commands.insert(name.to_owned());
                }
            }
            for name in &require.types {
                let name = registry.current(name);
                if !replaced.contains(name) {
                    selected.reach(registry, name)?;
                }
            }
        }
        let commands = selected.commands.union(&selected.replaced);
        for name in commands.cloned().collect::<Vec<_>>() {
            let command = registry.commands.get(&name);
            let command = command.ok_or_else(|| Error::Unknown(name.clone()))?;
            selected.reach(registry, &command.result)?;
            selected.reach_members(registry, &command.parameters)?;
        }
        Ok(selected)
    }

    /// The values of an enumeration the selection has, without repetitions.
    pub fn values<'a>(&self, values: &'a [Value]) -> Vec<&'a Value> {
        let mut seen = HashSet::new();
        let chosen = values.iter().filter(|value| match value.origin {
            Origin::Definition => true,
            Origin::Require { block, require } => self.origins.contains(&(block, require)),
        });
        chosen
            .filter(|value| seen.insert(value.name.as_str()))
            .collect()
    }

    fn reach_members(&mut self, registry: &Registry, members: &[Member]) -> Result<()> {
        for member in members {
            self.reach_declaration(registry, &member.declaration)?;
        }
        Ok(())
    }

    fn reach_declaration(&mut self, registry: &Registry, declaration: &Declaration) -> Result<()> {
        for length in &declaration.arrays {
            if let Length::Constant(name) = length {
                self.constants.insert(registry.current(name).to_owned());
            }
        }
        self.reach(registry, &declaration.base)
    }

    fn reach(&mut self, registry: &Registry, name: &str) -> Result<()> {
        let name = registry.current(name);
        let Some(declared) = registry.types.get(name) else {
            return Ok(());
        };
        if !self.types.insert(name.to_owned()) {
            return Ok(());
        }
        match declared {
            Type::Record(record) => self.reach_members(registry, &record.members),
            Type::Flags(flags) => match &flags.bits {
                Some(bits) => self.reach(registry, bits),
                None => Ok(()),
            },
            Type::Function(function) => {
                self.reach_declaration(registry, &function.result)?;
                self.reach_members(registry, &function.parameters)
            }
            Type::Base(Some(to)) => self.reach(registry, to),
            Type::Base(None) | Type::Address | Type::Handle(_) | Type::Enumeration(_) => Ok(()),
        }
    }
}
