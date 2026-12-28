use super::entry::Entry;
use super::module::Module;
use super::{Header, Lowering};
use crate::{Adaptation, Compiled, Error, Processor, Result, Stage};

/// Several shaders in one piece of code.
#[derive(Debug)]
pub struct Library {
    module: Module,
    entries: Vec<(String, Entry)>,
}

fn plain(name: &str) -> &str {
    name.strip_prefix('?')
        .and_then(|name| name.split('@').next())
        .unwrap_or(name)
}

impl Library {
    /// Reads the code of a library, given as what lies in its container.
    ///
    /// # Errors
    ///
    /// Fails when the code is damaged or no library.
    pub fn read(code: &[u32]) -> Result<Self> {
        let bitcode = Header::read(code).ok_or(Error::Truncated)?.bitcode(code)?;
        let module = Module::read(&bitcode)?;
        let entries = Entry::read_all(&module)?;
        Ok(Self { module, entries })
    }

    fn entry(&self, name: &str) -> Option<&(String, Entry)> {
        self.entries
            .iter()
            .find(|(known, _)| known == name || plain(known) == name)
    }

    /// The names of all shaders as their compiler wrote them.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(name, _)| name.as_str())
    }

    /// The stage of a shader, which may be named with or without what
    /// compilers add to names.
    #[must_use]
    pub fn stage(&self, name: &str) -> Option<Stage> {
        self.entry(name).map(|(_, entry)| entry.stage)
    }

    /// Whether two names stand for the same shader.
    #[must_use]
    pub fn is_same(&self, name: &str, other: &str) -> bool {
        name == other || plain(name) == other || name == plain(other)
    }

    /// Translates one of the shaders.
    ///
    /// # Errors
    ///
    /// Fails when there is no such shader or it does something nobody has
    /// taught this crate yet.
    pub fn compile(
        &self,
        name: &str,
        adaptation: &Adaptation,
        processor: Processor,
    ) -> Result<Compiled> {
        let (_, entry) = self
            .entry(name)
            .ok_or_else(|| Error::Undeclared(name.to_owned()))?;
        let interface = entry.interface();
        let mut lowering = Lowering::new(&self.module, entry, &interface, adaptation, processor);
        lowering.run()?;
        Ok(lowering.finish())
    }
}
