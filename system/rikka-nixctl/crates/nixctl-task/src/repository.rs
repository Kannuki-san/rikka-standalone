use std::path::PathBuf;

use crate::directory::Directory;
use crate::error::Result;
use crate::owner::Owner;
use crate::site::Site;
use crate::task::{Report, program, run_reported};

const REPOSITORY: &str = ".git";

pub(crate) struct NewFiles {
    owner: Owner,
    paths: Vec<PathBuf>,
}

impl NewFiles {
    pub(crate) fn of(directory: &Directory, site: &Site) -> Option<Self> {
        let paths: Vec<PathBuf> = directory.created().collect();
        let is_tracked = site
            .modules
            .ancestors()
            .any(|folder| folder.join(REPOSITORY).exists());
        (is_tracked && !paths.is_empty()).then(|| Self {
            owner: directory.owner(),
            paths,
        })
    }

    pub(crate) fn show_to_nix(&self, site: &Site, report: &mut dyn Report) {
        self.reported(&["add", "--intent-to-add", "--force"], site, report);
    }

    pub(crate) fn forget(&self, site: &Site, report: &mut dyn Report) {
        self.reported(
            &["rm", "--cached", "--quiet", "--ignore-unmatch", "--force"],
            site,
            report,
        );
    }

    fn reported(&self, arguments: &[&str], site: &Site, report: &mut dyn Report) {
        if let Err(error) = self.run(arguments, site, report) {
            report.output(&format!(
                "failed to update the git repository of the configuration: {error}"
            ));
        }
    }

    fn run(&self, arguments: &[&str], site: &Site, report: &mut dyn Report) -> Result<()> {
        let mut command = program(site, "git");
        command
            .arg("-C")
            .arg(&site.modules)
            .args(arguments)
            .arg("--")
            .args(&self.paths);
        self.owner.run_as(&mut command)?;
        run_reported(command, report)
    }
}
