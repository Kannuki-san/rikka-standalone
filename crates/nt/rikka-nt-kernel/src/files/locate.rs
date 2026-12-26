use std::path::{Path, PathBuf};

use rikka_nt_abi::NtStatus;

use super::streams::{Named, split};
use crate::drives::Drive;
use crate::objects::{Name, Object};
use crate::session::Session;
use crate::volume::Volume;

#[derive(Debug)]
pub(crate) enum Location {
    Disk {
        path: PathBuf,
        named: Named,
        wants_directory: bool,
    },
    Null,
    Device(String),
}

fn strip<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let head = path.get(..prefix.len())?;
    let rest = &path[prefix.len()..];
    (head.eq_ignore_ascii_case(prefix) && (rest.is_empty() || rest.starts_with('\\')))
        .then_some(rest)
}

fn disk(volume: &Volume, folder: Option<&Path>, relative: &str) -> Result<Location, NtStatus> {
    const NEVER_IN_NAMES: [char; 6] = ['<', '>', '"', '|', '?', '*'];
    let find = |relative: &str| match folder {
        Some(folder) => volume.resolve_below(folder, relative),
        None => volume.resolve(relative),
    };
    let is_own = std::ptr::eq(volume, &*Session::current().volume);
    if !is_own {
        let path = find(relative);
        if !relative.contains(':') || path.exists() {
            return Ok(Location::Disk {
                path,
                named: Named::Contents,
                wants_directory: relative.ends_with('\\'),
            });
        }
    } else if relative.contains(NEVER_IN_NAMES) {
        return Err(NtStatus::OBJECT_NAME_INVALID);
    }
    let (file, named) = split(relative)?;
    Ok(Location::Disk {
        path: find(file),
        named,
        wants_directory: file.ends_with('\\'),
    })
}

const LINK_LIMIT: u32 = 32;

fn dos_device(rest: &str, links: u32) -> Result<Location, NtStatus> {
    let rest = rest.trim_start_matches('\\');
    let (name, inside) = rest.split_at(rest.find('\\').unwrap_or(rest.len()));
    let drives = &Session::current().drives;
    if let Some(target) = drives.definition(name) {
        return located(&format!("{target}{inside}"), links + 1);
    }
    if let Some(drive) = drives.named(name) {
        if inside.is_empty() {
            return Ok(Location::Device(drive.device.clone()));
        }
        return disk(&drive.volume, None, inside);
    }
    if rest.eq_ignore_ascii_case("NUL") {
        return Ok(Location::Null);
    }
    Ok(Location::Device(format!("\\??\\{rest}")))
}

pub(crate) fn locate(name: &Name) -> Result<Location, NtStatus> {
    match name.root.as_deref() {
        Some(Object::File(folder)) => {
            let folder = folder.disk()?.path();
            let volume = Session::current().volume_of(&folder);
            return disk(&volume, Some(&folder), &name.path);
        }
        Some(_) => return Err(NtStatus::OBJECT_TYPE_MISMATCH),
        None => {}
    }
    located(&name.path, 0)
}

fn located(name: &str, links: u32) -> Result<Location, NtStatus> {
    if links > LINK_LIMIT {
        return Err(NtStatus::OBJECT_PATH_INVALID);
    }
    let path = name
        .strip_prefix('\\')
        .ok_or(NtStatus::OBJECT_PATH_SYNTAX_BAD)?;
    for prefix in ["??", "DosDevices", "GLOBAL??"] {
        if let Some(rest) = strip(path, prefix) {
            return dos_device(rest, links);
        }
    }
    if let Some(rest) = strip(path, "SystemRoot") {
        let relative = format!("Windows{rest}");
        return disk(&Session::current().volume, None, &relative);
    }
    if strip(path, "Device").is_some() {
        let is_it = |drive: &Drive| strip(name, &drive.device).is_some();
        if let Some(drive) = Session::current().drives.find(is_it) {
            let inside = &name[drive.device.len()..];
            if inside.is_empty() {
                return Ok(Location::Device(drive.device.clone()));
            }
            return disk(&drive.volume, None, inside);
        }
    }
    if strip(path, "Device\\Null").is_some() {
        return Ok(Location::Null);
    }
    Ok(Location::Device(name.to_owned()))
}
