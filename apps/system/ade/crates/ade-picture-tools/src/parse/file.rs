use std::path::{Component, Path, PathBuf};

use rikka_assist_steps::Parsed;
use rikka_paint_document::FileFormat;
use serde::Deserialize;
use serde_json::Value as Json;

use super::common::layer_ref;
use super::read;
use crate::order::{Order, Request, SaveOrder};
use crate::vocabulary::formats;

const QUALITIES: std::ops::RangeInclusive<u8> = 1..=100;
const LONGEST_NAME: usize = 120;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveArgs {
    #[serde(default)]
    layer: Option<Json>,
    #[serde(default)]
    document: Option<String>,
    path: String,
    #[serde(default)]
    quality: Option<u8>,
    #[serde(default)]
    overwrite: bool,
}

pub(crate) fn save(input: Json, home: Option<&Path>) -> Parsed<Order> {
    let args: SaveArgs = read(input)?;
    let path = writable(Path::new(&args.path), home)?;
    if let Some(quality) = args.quality
        && !QUALITIES.contains(&quality)
    {
        return Err(format!("quality is {quality}; use 1–100"));
    }
    Ok(Order {
        document: args.document,
        request: Request::Save(SaveOrder {
            layer: args.layer.as_ref().map(layer_ref).transpose()?,
            path,
            quality: args.quality,
            overwrite: args.overwrite,
        }),
    })
}

pub(crate) fn stem(name: &str) -> Parsed<String> {
    let name = name.trim();
    let is_plain = !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\0'])
        && name.len() <= LONGEST_NAME;
    match is_plain {
        true => Ok(name.to_owned()),
        false => Err(format!(
            "\"{name}\" cannot name a file; give a short name without slashes"
        )),
    }
}

/// A place inside the home folder, written out plainly.
pub(crate) fn folder(path: &Path, home: Option<&Path>) -> Parsed<PathBuf> {
    let displayed = path.display();
    let home = home.ok_or("there is no home folder to save into")?;
    if !path.is_absolute() {
        return Err(format!(
            "{displayed} is not absolute; give the whole path, inside {}",
            home.display()
        ));
    }
    if path
        .components()
        .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
    {
        return Err(format!(
            "{displayed} climbs with . or ..; give a plain path"
        ));
    }
    if !path.starts_with(home) || path == home {
        return Err(format!(
            "{displayed} lies outside the home folder; save inside {}",
            home.display()
        ));
    }
    Ok(path.to_path_buf())
}

pub(crate) fn writable(path: &Path, home: Option<&Path>) -> Parsed<PathBuf> {
    let path = folder(path, home)?;
    let displayed = path.display();
    if FileFormat::for_path(&path).is_none() {
        return Err(format!(
            "{displayed} has no extension a picture is written with; use {}",
            formats()
        ));
    }
    if path.is_dir() {
        return Err(format!("{displayed} is a folder"));
    }
    Ok(path)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenArgs {
    path: String,
}

pub(crate) fn open(input: Json) -> Parsed<Order> {
    let args: OpenArgs = read(input)?;
    let path = PathBuf::from(&args.path);
    if !path.is_absolute() {
        return Err(format!(
            "{} is not absolute; give the whole path",
            args.path
        ));
    }
    if !path.is_file() {
        return Err(format!("there is no file at {}", args.path));
    }
    Ok(Order {
        document: None,
        request: Request::Open(path),
    })
}
