use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::os::fd::AsFd;
use std::path::Path;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Descriptor;
use rustix::fs::MemfdFlags;

use super::{marks, refused};
use crate::session::Session;

const KIND: &str = ":$DATA";

#[derive(Debug)]
pub(crate) struct Stream {
    owner: Descriptor,
    name: String,
    is_changeable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Named {
    Contents,
    Stream(String),
}

pub(super) fn split(path: &str) -> Result<(&str, Named), NtStatus> {
    let last = path.rfind('\\').map_or(0, |at| at + 1);
    let Some(at) = path[last..].find(':').map(|at| last + at) else {
        return Ok((path, Named::Contents));
    };
    let (name, kind) = match path[at + 1..].split_once(':') {
        Some((name, kind)) => (name, kind),
        None => (&path[at + 1..], ""),
    };
    let is_data = kind.is_empty() || kind.eq_ignore_ascii_case(&KIND[1..]);
    let named = match (name, is_data) {
        (_, false) if kind.eq_ignore_ascii_case("$INDEX_ALLOCATION") => Named::Contents,
        ("", true) if !kind.is_empty() => Named::Contents,
        ("", _) | (_, false) => return Err(NtStatus::OBJECT_NAME_INVALID),
        (name, true) => Named::Stream(name.to_owned()),
    };
    Ok((&path[..at], named))
}

impl Stream {
    pub(super) fn open(
        path: &Path,
        name: &str,
        is_changeable: bool,
        may_create: bool,
    ) -> Result<(Self, std::fs::File, bool), NtStatus> {
        let layers = Session::current().volume.layers();
        if is_changeable {
            layers.bring_up(path).map_err(refused)?;
        }
        let owner = std::fs::File::open(layers.actual(path));
        let owner = owner.map_err(|_| NtStatus::OBJECT_NAME_NOT_FOUND)?;
        let known = marks::streams(&owner);
        let known = known
            .into_iter()
            .find(|known| known.eq_ignore_ascii_case(name));
        let is_known = known.is_some();
        if !is_known && !may_create {
            return Err(NtStatus::OBJECT_NAME_NOT_FOUND);
        }
        let name = format!("{}{}", marks::STREAM, known.as_deref().unwrap_or(name));
        let contents = marks::get(&owner, &name).unwrap_or_default();
        if !is_known {
            marks::set(&owner, &name, &[])?;
        }
        let memory = rustix::fs::memfd_create(c"stream", MemfdFlags::CLOEXEC).map_err(refused)?;
        let mut memory = std::fs::File::from(memory);
        memory
            .write_all(&contents)
            .map_err(|_| NtStatus::NO_MEMORY)?;
        let stream = Self {
            owner: Descriptor::new(owner.into()),
            name,
            is_changeable,
        };
        Ok((stream, memory, is_known))
    }

    pub(super) fn owner(&self) -> &Descriptor {
        &self.owner
    }

    pub(super) fn store(&self, memory: &Descriptor) -> Result<(), NtStatus> {
        if !self.is_changeable {
            return Ok(());
        }
        let copy = memory.as_fd().try_clone_to_owned();
        let mut memory = std::fs::File::from(copy.map_err(|_| NtStatus::NO_MEMORY)?);
        let mut contents = Vec::new();
        memory
            .seek(SeekFrom::Start(0))
            .and_then(|_| memory.read_to_end(&mut contents))
            .map_err(|_| NtStatus::UNSUCCESSFUL)?;
        marks::set(&self.owner, &self.name, &contents)
    }

    pub(super) fn delete(&self) -> Result<(), NtStatus> {
        marks::remove(&self.owner, &self.name)
    }
}

pub(crate) fn list(file: impl AsFd) -> Vec<(String, u64)> {
    marks::streams(&file)
        .into_iter()
        .map(|name| {
            let contents = marks::get(&file, &format!("{}{name}", marks::STREAM));
            let len = contents.map_or(0, |contents| contents.len() as u64);
            (format!(":{name}{KIND}"), len)
        })
        .collect()
}

pub(super) fn forget(file: impl AsFd) -> Result<(), NtStatus> {
    marks::streams(&file)
        .into_iter()
        .try_for_each(|name| marks::remove(&file, &format!("{}{name}", marks::STREAM)))
}
