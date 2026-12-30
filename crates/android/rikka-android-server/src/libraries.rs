use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rikka_android_package::Manifest;
use rikka_android_types::{ApplicationInfo, SharedLibraryInfo, VersionedPackage};
use rikka_xml::Element;

use crate::packages::ANDROID;
use crate::{Error, Result};

const FOLDER: &str = "system/etc/permissions";
const LIBRARY: &str = "library";
const HTTP: &str = "org.apache.http.legacy";
const HTTP_LEFT_IN: i32 = 28;
const ANY_VERSION: i64 = -1;
const NO_VERSION: i64 = 0;

#[derive(Clone, Debug)]
struct Library {
    file: String,
    dependencies: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Libraries(BTreeMap<String, Library>);

impl Library {
    fn read(element: &Element<'_>) -> Option<(String, Self)> {
        let dependencies = element.attribute("dependency").unwrap_or_default();
        let dependencies = dependencies.split(':').filter(|name| !name.is_empty());
        let library = Self {
            file: element.attribute("file")?.to_owned(),
            dependencies: dependencies.map(str::to_owned).collect(),
        };
        Some((element.attribute("name")?.to_owned(), library))
    }
}

impl Libraries {
    pub(crate) fn load(android: &Path) -> Result<Self> {
        let mut libraries = BTreeMap::new();
        for file in fs::read_dir(android.join(FOLDER))? {
            let text = fs::read_to_string(file?.path())?;
            let root = rikka_xml::parse(&text).map_err(Error::Permissions)?;
            libraries.extend(root.children_named(LIBRARY).filter_map(Library::read));
        }
        Ok(Self(libraries))
    }

    pub(crate) fn names(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }

    fn info(&self, name: &str) -> Option<SharedLibraryInfo> {
        let library = self.0.get(name)?;
        let dependencies = library.dependencies.iter();
        let dependencies = dependencies.filter_map(|name| self.info(name)).map(Some);
        Some(SharedLibraryInfo {
            path: Some(library.file.clone()),
            name: Some(name.to_owned()),
            version: ANY_VERSION,
            declaring_package: VersionedPackage {
                name: Some(ANDROID.to_owned()),
                version_code: NO_VERSION,
            },
            dependencies: Some(dependencies.collect()),
            ..SharedLibraryInfo::default()
        })
    }

    pub(crate) fn link(&self, application: &mut ApplicationInfo, manifest: &Manifest) {
        let used = manifest
            .used_libraries
            .iter()
            .map(|(name, _)| name.as_str());
        let implied = (application.target_sdk < HTTP_LEFT_IN).then_some(HTTP);
        let mut names: Vec<_> = used.chain(implied).collect();
        names.sort_unstable();
        names.dedup();
        let infos: Vec<_> = names.iter().filter_map(|name| self.info(name)).collect();
        if infos.is_empty() {
            return;
        }
        let files = infos.iter().map(|info| info.path.clone());
        application.shared_library_files = Some(files.collect());
        application.shared_libraries = Some(infos.into_iter().map(Some).collect());
    }
}
