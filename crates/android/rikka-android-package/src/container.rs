use std::fs;
use std::path::{Path, PathBuf};

use rikka_archive::Archive;

use crate::Result;

const MANIFEST: &str = "AndroidManifest.xml";
const PACKAGE: &str = "apk";
const EXPANSION: &str = "obb";
/// Folders with whole apps for devices that know no splits.
const ALTERNATIVES: [&str; 2] = ["standalones", "instant"];

/// The files of an app that come in one file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    pub packages: Vec<PathBuf>,
    /// Large files games look for among the shared ones.
    pub expansions: Vec<PathBuf>,
}

/// Takes apart a file that has all packages of an app in it, into `folder`. A
/// package is left where it is.
pub fn unpack(file: &Path, folder: &Path) -> Result<Contents> {
    let mut archive = Archive::open(file)?;
    if archive.find(MANIFEST).is_some() {
        return Ok(Contents {
            packages: vec![file.to_owned()],
            expansions: Vec::new(),
        });
    }
    let mut contents = Contents::default();
    let wanted: Vec<_> = archive
        .entries()
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let path = Path::new(entry.name());
            let first = path.iter().next()?.to_str()?;
            let kind = path.extension()?.to_str()?;
            let is_wanted = [PACKAGE, EXPANSION].contains(&kind) && !ALTERNATIVES.contains(&first);
            is_wanted.then(|| (index, kind == PACKAGE, path.file_name().map(PathBuf::from)))
        })
        .collect();
    for (index, is_package, name) in wanted {
        let path = folder.join(name.unwrap_or_default());
        archive.copy_entry(index, &mut fs::File::create(&path)?)?;
        match is_package {
            true => contents.packages.push(path),
            false => contents.expansions.push(path),
        }
    }
    Ok(contents)
}
