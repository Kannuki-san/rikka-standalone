use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::chart::{Scheme, chart};
use crate::error::{Error, Result};
use crate::pages::{Chart, PAGES, Page};
use crate::readme::readme;
use crate::results::{Case, Results};

const RESULTS: &str = "results";
const CHARTS: &str = "charts";
const README: &str = "README.md";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendered {
    files: BTreeMap<PathBuf, String>,
}

#[derive(Debug)]
pub(crate) struct Recorded {
    pub(crate) page: Page,
    pub(crate) results: Results,
}

pub fn render(workspace: &Path) -> Result<Rendered> {
    let mut recorded = Vec::new();
    for page in PAGES {
        let path = workspace.join(RESULTS).join(format!("{}.json", page.suite));
        if path.is_file() {
            let results = Results::read(&path)?;
            check(&page, &results)?;
            recorded.push(Recorded { page, results });
        }
    }
    let mut files = BTreeMap::new();
    for one in &recorded {
        for figure in one.page.charts {
            let groups: Vec<(&str, &Case)> = one.groups(figure).collect();
            let title = format!("{}: {}", one.page.title, figure.title);
            for scheme in Scheme::ALL {
                let path = chart_path(&one.page, figure, scheme);
                files.insert(PathBuf::from(path), chart(&title, &groups, scheme)?);
            }
        }
    }
    files.insert(PathBuf::from(README), readme(&recorded)?);
    Ok(Rendered { files })
}

impl Rendered {
    #[must_use]
    pub fn files(&self) -> &BTreeMap<PathBuf, String> {
        &self.files
    }

    pub fn write(&self, workspace: &Path) -> Result<()> {
        let charts = workspace.join(CHARTS);
        std::fs::create_dir_all(&charts).map_err(Error::file(&charts))?;
        for entry in std::fs::read_dir(&charts).map_err(Error::file(&charts))? {
            let chart = entry.map_err(Error::file(&charts))?.path();
            let is_drawn = chart
                .extension()
                .is_some_and(|extension| extension == "svg");
            let is_current = chart
                .strip_prefix(workspace)
                .is_ok_and(|path| self.files.contains_key(path));
            if is_drawn && !is_current {
                std::fs::remove_file(&chart).map_err(Error::file(&chart))?;
            }
        }
        for (path, contents) in &self.files {
            let path = workspace.join(path);
            std::fs::write(&path, contents).map_err(Error::file(&path))?;
        }
        Ok(())
    }
}

impl Recorded {
    pub(crate) fn groups<'a>(
        &'a self,
        figure: &'a Chart,
    ) -> impl Iterator<Item = (&'a str, &'a Case)> {
        figure.groups.iter().filter_map(|group| {
            let case = self.results.cases.iter().find(|case| case.id == group.case);
            Some((group.label, case?))
        })
    }
}

pub(crate) fn chart_path(page: &Page, figure: &Chart, scheme: Scheme) -> String {
    format!(
        "{CHARTS}/{}-{}-{}.svg",
        page.suite,
        figure.key,
        scheme.name()
    )
}

fn check(page: &Page, results: &Results) -> Result<()> {
    if results.suite != page.suite {
        return Err(Error::UnknownSuite(results.suite.clone()));
    }
    let published = || {
        page.charts
            .iter()
            .flat_map(|figure| figure.groups)
            .map(|group| group.case)
    };
    for case in &results.cases {
        if !published().any(|id| id == case.id) {
            return Err(Error::Unpublished {
                suite: results.suite.clone(),
                case: case.id.clone(),
            });
        }
    }
    for id in published() {
        if !results.cases.iter().any(|case| case.id == id) {
            return Err(Error::Unmeasured {
                suite: page.suite,
                case: id,
            });
        }
    }
    Ok(())
}
