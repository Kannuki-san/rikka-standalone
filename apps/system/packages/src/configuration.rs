use std::collections::BTreeSet;
use std::path::Path;

use rikka_nix::{
    Action, AttrPath, CATALOG, Distribution, Document, Draft, Error, Module, Modules, Packages,
    Request, Sources,
};

use crate::apps::Apps;
use crate::integration::Writes;

const SYSTEM_PACKAGES: &str = "environment.systemPackages";

const ALLOW_UNFREE: &str = "nixpkgs.config.allowUnfree";

const NVIDIA_DRIVER: &str = "hardware.nvidia.package";

const KERNEL_PACKAGES: [&str; 3] = ["config", "boot", "kernelPackages"];

#[derive(Debug)]
pub(crate) struct Declared {
    pub(crate) packages: Vec<String>,
    pub(crate) sources: Sources,
    pub(crate) driver: Option<String>,
    pub(crate) integration: Document,
    pub(crate) unfree: bool,
    pub(crate) distribution: Option<Distribution>,
    pub(crate) apps: BTreeSet<String>,
    pub(crate) modules: Modules,
}

impl Declared {
    pub(crate) fn read() -> rikka_nix::Result<Self> {
        let modules = Modules::system()?;
        let packages = modules
            .get(Module::Packages)
            .get::<Packages>(SYSTEM_PACKAGES)?
            .unwrap_or_default();
        let distribution = match Path::new(CATALOG).exists() {
            true => Some(Distribution::system()?),
            false => None,
        };
        let apps = match &distribution {
            Some(distribution) => distribution.chosen(modules.get(Module::Apps))?,
            None => BTreeSet::new(),
        };
        Ok(Self {
            packages: packages.names().collect(),
            sources: Sources::read(modules.get(Module::Sources))?,
            driver: kernel_driver(modules.get(Module::Desktop))?,
            integration: modules.get(Module::Integration).clone(),
            unfree: modules.get(Module::Nix).get::<bool>(ALLOW_UNFREE)? == Some(true),
            distribution,
            apps,
            modules,
        })
    }
}

fn kernel_driver(desktop: &Document) -> rikka_nix::Result<Option<String>> {
    let package = match desktop.get::<AttrPath>(NVIDIA_DRIVER) {
        Ok(package) => package,
        Err(error) => {
            tracing::info!(%error, "leaving the graphics driver out of kernel checks");
            None
        }
    };
    let kernel_packages = AttrPath::new(KERNEL_PACKAGES)?;
    Ok(package
        .and_then(|package| package.strip_prefix(&kernel_packages))
        .map(|driver| driver.segments().join(".")))
}

#[derive(Debug)]
pub(crate) struct Changes {
    pub(crate) packages: Vec<String>,
    pub(crate) sources: Option<Sources>,
    pub(crate) writes: Writes,
    pub(crate) apps: Apps,
}

impl Changes {
    pub(crate) fn request(&self, declared: Modules) -> rikka_nix::Result<Request> {
        let mut draft = Draft::new(declared);
        draft
            .edited_mut(Module::Packages)
            .set(SYSTEM_PACKAGES, Packages::new(&self.packages))?;
        if let Some(sources) = &self.sources {
            *draft.edited_mut(Module::Sources) = sources.document().map_err(Error::from)?;
        }
        self.writes
            .apply_to(draft.edited_mut(Module::Integration))?;
        self.apps.write(draft.edited_mut(Module::Apps))?;
        if self.writes.unfree {
            draft.edited_mut(Module::Nix).set(ALLOW_UNFREE, true)?;
        }
        Ok(draft.request(Action::Switch))
    }
}
