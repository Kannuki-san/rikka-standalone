use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::error::{Error, Result};

const LOCK: &str = "Cargo.lock";
const MANIFEST: &str = "Cargo.toml";
const SHORT_COMMIT: usize = 9;

#[derive(Clone, Debug)]
pub struct Workspace {
    folder: PathBuf,
}

#[derive(Deserialize)]
struct Lock {
    package: Vec<Locked>,
}

#[derive(Deserialize)]
struct Locked {
    name: String,
    version: String,
}

impl Workspace {
    pub fn find() -> Result<Self> {
        let here = std::env::current_dir().map_err(Error::file("."))?;
        here.ancestors()
            .find(|folder| folder.join(LOCK).is_file())
            .map(|folder| Self {
                folder: folder.to_owned(),
            })
            .ok_or(Error::Outside(here))
    }

    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub(crate) fn locked_version(&self, name: &'static str) -> Result<String> {
        let lock: Lock = read_toml(&self.folder.join(LOCK))?;
        let mut versions = lock
            .package
            .into_iter()
            .filter(|package| package.name == name)
            .map(|package| package.version);
        let first = versions.next().ok_or(Error::UnknownVersion(name))?;
        let all: Vec<String> = std::iter::once(first.clone()).chain(versions).collect();
        if all.len() == 1 {
            return Ok(first);
        }
        let required = self.required_version(name)?;
        let extended = format!("{required}.");
        all.into_iter()
            .find(|version| *version == required || version.starts_with(&extended))
            .ok_or(Error::UnknownVersion(name))
    }

    fn required_version(&self, name: &'static str) -> Result<String> {
        let manifest: toml::Table = read_toml(&self.folder.join(MANIFEST))?;
        let dependency = manifest
            .get("workspace")
            .and_then(|workspace| workspace.get("dependencies")?.get(name))
            .ok_or(Error::UnknownVersion(name))?;
        dependency
            .as_str()
            .or_else(|| dependency.get("version")?.as_str())
            .map(|version| version.trim_start_matches('=').to_owned())
            .ok_or(Error::UnknownVersion(name))
    }

    pub(crate) fn archive_version(&self, package: &str, archive: &'static str) -> Result<String> {
        let manifest: toml::Table = read_toml(&self.folder.join(package).join(MANIFEST))?;
        let url = ["package", "metadata", "rikka", "archives", archive, "url"]
            .iter()
            .try_fold(&toml::Value::Table(manifest), |table, key| table.get(key))
            .and_then(toml::Value::as_str)
            .ok_or(Error::UnknownVersion(archive))?
            .to_owned();
        let file = url.rsplit('/').next().unwrap_or(&url);
        let name = file.split(".tar.").next().unwrap_or(file);
        let version = name
            .strip_prefix(archive)
            .unwrap_or(name)
            .trim_start_matches(['-', 'v']);
        let is_commit = version.len() == 40 && version.bytes().all(|byte| byte.is_ascii_hexdigit());
        Ok(match is_commit {
            true => version[..SHORT_COMMIT].to_owned(),
            false => version.to_owned(),
        })
    }

    pub(crate) fn commit(&self) -> Result<String> {
        let commit = self.git("rev-parse", &[&format!("--short={SHORT_COMMIT}"), "HEAD"])?;
        let changed = self.git(
            "status",
            &[
                "--porcelain",
                "--",
                ":/",
                ":(exclude)results",
                ":(exclude)charts",
                ":(exclude)README.md",
            ],
        )?;
        Ok(match changed.is_empty() {
            true => commit,
            false => format!("{commit} with local changes"),
        })
    }

    fn git(&self, command: &'static str, arguments: &[&str]) -> Result<String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.folder)
            .arg(command)
            .args(arguments)
            .output()
            .map_err(Error::file("git"))?;
        match output.status.success() {
            true => Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned()),
            false => Err(Error::Git(command)),
        }
    }
}

fn read_toml<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let text = std::fs::read_to_string(path).map_err(Error::file(path))?;
    toml::from_str(&text).map_err(|source| Error::Toml {
        path: path.to_owned(),
        source,
    })
}
