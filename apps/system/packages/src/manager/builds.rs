use std::collections::BTreeMap;

use nix_sources::Buildable;
use rikka_app::prelude::*;

use super::Manager;
use crate::builds::{Build, Origin};
use crate::package_id::PackageId;

impl Manager {
    pub(super) fn check_builds(&mut self) {
        let Some(shelves) = &self.repositories.shelves else {
            return;
        };
        let unchecked = self.builds.unchecked(self.wanted_builds());
        for (build, origin) in unchecked {
            let shelves = shelves.clone();
            let cancel = self.builds.start(build.clone(), origin.clone());
            spawn_blocking(
                move || {
                    let checked = shelves.check(origin.kind, &origin.locked, &build.what, &cancel);
                    (build, origin, checked)
                },
                |manager: &mut Manager,
                 (build, origin, checked): (Build, Origin, nix_sources::Result<()>)| {
                    match manager.builds.finish(&build, &origin, checked) {
                        true => motion::reshape(),
                        false => skip_view(),
                    }
                },
            );
        }
    }

    fn wanted_builds(&self) -> BTreeMap<Build, Origin> {
        let sources = self.plan.sources();
        let packages = self.plan.added().into_iter().filter_map(|package| {
            Some(Build {
                source: package.source?.to_string(),
                what: Buildable::Package(package.attribute),
            })
        });
        let kernel = sources.new_kernel().map(|(source, kernel)| Build {
            source: source.to_owned(),
            what: Buildable::Kernel {
                attribute: kernel.to_owned(),
                driver: self.driver.clone(),
            },
        });
        packages
            .chain(kernel)
            .filter_map(|build| {
                let flake = sources.flake(&build.source)?;
                let origin = Origin {
                    kind: flake.kind,
                    locked: flake.locked.clone(),
                };
                Some((build, origin))
            })
            .collect()
    }

    pub(crate) fn drop_build(&mut self, build: &Build) {
        match &build.what {
            Buildable::Package(attribute) => {
                self.revert(&PackageId::from_source(build.source.as_str(), attribute));
            }
            Buildable::Kernel { .. } => {
                motion::reshape();
                self.plan.sources_mut().revert_kernel();
                self.check_builds();
            }
        }
    }
}
