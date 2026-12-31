use std::path::{Path, PathBuf};

use ade_command::Commands;
use ade_guide::Guides;
use ade_scope::Scope;
use ade_skill::Skills;

use crate::project::realm::Realm;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Catalogs {
    pub(crate) skills: Skills,
    pub(crate) commands: Commands,
    pub(crate) guides: Guides,
}

impl Catalogs {
    pub(crate) fn find(realm: Realm, root: &Path) -> Catalogs {
        match realm {
            Realm::Chat => Catalogs::default(),
            Realm::Project => Catalogs::of_project(root),
        }
    }

    fn of_project(root: &Path) -> Catalogs {
        Catalogs {
            skills: Skills::find(Some(root)),
            commands: Commands::find(Some(root)),
            guides: Guides::find(Some(root)),
        }
    }

    pub(crate) fn project_folders(root: &Path) -> impl Iterator<Item = PathBuf> {
        [
            Skills::folder(Scope::Project, Some(root)),
            Commands::folder(Scope::Project, Some(root)),
        ]
        .into_iter()
        .flatten()
    }

    pub(crate) fn report(&self) {
        let diagnostics = self
            .skills
            .diagnostics()
            .iter()
            .chain(self.commands.diagnostics())
            .chain(self.guides.diagnostics());
        for diagnostic in diagnostics {
            tracing::info!(
                path = %diagnostic.path().display(),
                "{}",
                diagnostic.message()
            );
        }
    }
}
