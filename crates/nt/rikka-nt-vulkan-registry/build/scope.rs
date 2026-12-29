use std::collections::BTreeSet;

use rikka_vulkan_scanner::{Block, Registry, Type};

const PLATFORMS: [&str; 2] = ["provisional", "win32"];

/// What programs of Windows can reach.
pub(crate) struct Scope<'a> {
    pub(crate) commands: BTreeSet<&'a str>,
    pub(crate) extensions: BTreeSet<&'a str>,
    /// The structures and unions, by their current names.
    pub(crate) records: BTreeSet<&'a str>,
}

impl<'a> Scope<'a> {
    pub(crate) fn of(registry: &'a Registry) -> Self {
        let is_reachable = |block: &&Block| {
            let platform = block.platform.as_deref();
            block.is_supported && platform.is_none_or(|platform| PLATFORMS.contains(&platform))
        };
        let mut scope = Self {
            commands: BTreeSet::new(),
            extensions: BTreeSet::new(),
            records: BTreeSet::new(),
        };
        for block in registry.blocks.iter().filter(is_reachable) {
            if block.version.is_none() && !block.name.starts_with("vulkan_video_") {
                scope.extensions.insert(&block.name);
            }
            for require in &block.requires {
                for name in &require.types {
                    scope.reach(registry, name);
                }
                for name in &require.commands {
                    scope.commands.insert(name);
                    if let Some(command) = registry.commands.get(registry.current(name)) {
                        for parameter in &command.parameters {
                            scope.reach(registry, &parameter.declaration.base);
                        }
                    }
                }
            }
        }
        scope
    }

    fn reach(&mut self, registry: &'a Registry, name: &'a str) {
        let name = registry.current(name);
        if let Some(Type::Record(record)) = registry.types.get(name)
            && self.records.insert(name)
        {
            for member in &record.members {
                self.reach(registry, &member.declaration.base);
            }
        }
    }
}
