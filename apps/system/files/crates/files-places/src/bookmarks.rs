use std::io::{Error, ErrorKind, Result};
use std::path::PathBuf;

use files_core::Location;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bookmark {
    pub(crate) at: Location,
    pub(crate) name: String,
}

impl Bookmark {
    fn parse(line: &str) -> Option<Bookmark> {
        let line = line.trim();
        let (uri, label) = line.split_once(' ').unwrap_or((line, ""));
        let at = Location::parse(uri)?;
        let name = match label.trim() {
            "" => at.name(),
            label => label.to_owned(),
        };
        Some(Bookmark { at, name })
    }
}

pub(crate) fn load() -> Result<Vec<Bookmark>> {
    Ok(lines()?
        .iter()
        .filter_map(|line| Bookmark::parse(line))
        .collect())
}

pub fn add(at: &Location, name: Option<&str>) -> Result<()> {
    let mut lines = lines()?;
    if position(&lines, at).is_some() {
        return Ok(());
    }
    lines.push(match name.filter(|name| *name != at.name()) {
        Some(name) => format!("{} {name}", at.as_str()),
        None => at.as_str().to_owned(),
    });
    write(&lines)
}

pub fn remove(at: &Location) -> Result<()> {
    let mut lines = lines()?;
    let before = lines.len();
    lines.retain(|line| !marks(line, at));
    if lines.len() == before {
        return Ok(());
    }
    write(&lines)
}

pub fn reorder(moved: &Location, before: &Location) -> Result<()> {
    let mut lines = lines()?;
    let (Some(from), Some(to)) = (position(&lines, moved), position(&lines, before)) else {
        return Ok(());
    };
    if from == to {
        return Ok(());
    }
    let pin = lines.remove(from);
    lines.insert(to, pin);
    write(&lines)
}

fn position(lines: &[String], at: &Location) -> Option<usize> {
    lines.iter().position(|line| marks(line, at))
}

fn marks(line: &str, at: &Location) -> bool {
    Bookmark::parse(line).is_some_and(|bookmark| bookmark.at == *at)
}

fn path() -> Option<PathBuf> {
    Some(rikka_dirs::config_home()?.join("gtk-3.0").join("bookmarks"))
}

fn lines() -> Result<Vec<String>> {
    let Some(path) = path() else {
        return Ok(Vec::new());
    };
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text.lines().map(ToOwned::to_owned).collect()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

fn write(lines: &[String]) -> Result<()> {
    let path = path().ok_or_else(|| Error::new(ErrorKind::NotFound, "no configuration folder"))?;
    let text: String = lines.iter().flat_map(|line| [line, "\n"]).collect();
    rikka_fs::replace(path, text)
}
