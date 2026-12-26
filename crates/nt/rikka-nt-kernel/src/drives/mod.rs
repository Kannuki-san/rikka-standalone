mod block;
mod following;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rikka_mounts::Mount;
use rikka_nt_abi::NtStatus;
use rikka_nt_shared::RwLock;

use crate::objects::Namespace;
use crate::subsystem::Presence;
use crate::volume::Volume;

pub(crate) use block::{Disk, Part};
pub(crate) use following::follow;

pub(crate) const SYSTEM_LETTER: char = 'C';
const HOST_LETTER: char = 'Z';
const FIRST_FREE_LETTER: char = 'D';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Medium {
    Fixed,
    Removable,
    Optical,
    Remote,
}

impl Medium {
    fn of(mount: &Mount) -> Self {
        const REMOTE: [&str; 6] = ["9p", "cifs", "fuse.rclone", "fuse.sshfs", "nfs4", "smb3"];
        let is_remote = REMOTE.contains(&mount.filesystem.as_str()) || mount.filesystem == "nfs";
        if is_remote {
            return Self::Remote;
        }
        match Disk::holding(&mount.source) {
            Some(disk) if disk.is_optical() => Self::Optical,
            Some(disk) if disk.is_removable() => Self::Removable,
            _ => Self::Fixed,
        }
    }

    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Removable => 2,
            Self::Fixed => 3,
            Self::Remote => 4,
            Self::Optical => 5,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Drive {
    pub(crate) letter: char,
    pub(crate) device: String,
    pub(crate) name: String,
    pub(crate) medium: Medium,
    pub(crate) label: String,
    pub(crate) file_system: String,
    source: String,
    pub(crate) volume: Arc<Volume>,
}

impl Drive {
    fn new(letter: char, number: u32, volume: Arc<Volume>) -> Self {
        Self {
            letter,
            device: format!("\\Device\\HarddiskVolume{number}"),
            name: format!("Volume{{5f3c1e0a-6a1d-4c55-9b7e-{number:012}}}"),
            medium: Medium::Fixed,
            label: String::new(),
            file_system: "NTFS".to_owned(),
            source: String::new(),
            volume,
        }
    }

    fn of_mount(letter: char, number: u32, mount: &Mount, host: &Volume) -> Self {
        let medium = Medium::of(mount);
        let drive = Self::new(letter, number, Arc::new(host.beside(&mount.at)));
        let label = mount.at.file_name().unwrap_or_default();
        Self {
            device: match medium {
                Medium::Optical => format!("\\Device\\CdRom{number}"),
                _ => drive.device,
            },
            medium,
            label: label.to_string_lossy().into_owned(),
            file_system: match mount.filesystem.as_str() {
                "vfat" => "FAT32",
                "exfat" => "exFAT",
                "iso9660" => "CDFS",
                "udf" => "UDF",
                _ => "NTFS",
            }
            .to_owned(),
            source: mount.source.clone(),
            ..drive
        }
    }

    pub(crate) fn root(&self) -> &Path {
        self.volume.root()
    }

    pub(crate) fn disk(&self) -> Option<Disk> {
        if self.source.is_empty() {
            let mount = rikka_mounts::containing(self.root())?;
            return Disk::holding(&mount.source);
        }
        Disk::holding(&self.source)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Place {
    pub(crate) drive: Arc<Drive>,
    pub(crate) path: String,
}

impl Place {
    pub(crate) fn dos_path(&self) -> String {
        format!("{}:{}", self.drive.letter, self.path)
    }

    pub(crate) fn device_path(&self) -> String {
        format!("{}{}", self.drive.device, self.path)
    }
}

#[derive(Debug)]
pub(crate) struct Drives {
    system: Arc<Drive>,
    host: Arc<Drive>,
    plugged: RwLock<Vec<Arc<Drive>>>,
    defined: RwLock<BTreeMap<String, Vec<String>>>,
    next_number: AtomicU32,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Redefinition {
    pub(crate) removes: bool,
    pub(crate) is_exact: bool,
}

impl Drives {
    pub(crate) fn new(volume: Arc<Volume>, host: Arc<Volume>) -> Self {
        Self {
            system: Arc::new(Drive::new(SYSTEM_LETTER, 1, volume)),
            host: Arc::new(Drive::new(HOST_LETTER, 2, host)),
            plugged: RwLock::default(),
            defined: RwLock::default(),
            next_number: AtomicU32::new(3),
        }
    }

    pub(crate) fn all(&self) -> Vec<Arc<Drive>> {
        let plugged = self.plugged.read();
        [&self.system]
            .into_iter()
            .chain(plugged.iter())
            .chain([&self.host])
            .cloned()
            .collect()
    }

    pub(crate) fn find(&self, is_wanted: impl Fn(&Drive) -> bool) -> Option<Arc<Drive>> {
        for fixed in [&self.system, &self.host] {
            if is_wanted(fixed) {
                return Some(fixed.clone());
            }
        }
        let plugged = self.plugged.read();
        plugged.iter().find(|drive| is_wanted(drive)).cloned()
    }

    pub(crate) fn named(&self, name: &str) -> Option<Arc<Drive>> {
        if let [letter, b':'] = name.as_bytes() {
            let letter = char::from(letter.to_ascii_uppercase());
            return self.find(|drive| drive.letter == letter);
        }
        name.get(..7)
            .filter(|start| start.eq_ignore_ascii_case("Volume{"))?;
        self.find(|drive| drive.name.eq_ignore_ascii_case(name))
    }

    pub(crate) fn place_of(&self, path: &Path) -> Place {
        let on = |drive: &Arc<Drive>| {
            let path = drive.volume.relative(path)?;
            let drive = drive.clone();
            Some(Place { drive, path })
        };
        let plugged = || {
            let plugged = self.plugged.read();
            let holding = plugged
                .iter()
                .filter(|drive| path.starts_with(drive.root()));
            on(holding.max_by_key(|drive| drive.root().as_os_str().len())?)
        };
        on(&self.system)
            .or_else(plugged)
            .or_else(|| on(&self.host))
            .unwrap_or_else(|| Place {
                drive: self.host.clone(),
                path: String::from("\\"),
            })
    }

    pub(crate) fn definition(&self, name: &str) -> Option<String> {
        let defined = self.defined.read();
        if defined.is_empty() {
            return None;
        }
        defined.get(&name.to_uppercase())?.first().cloned()
    }

    pub(crate) fn define(
        &self,
        namespace: &Namespace,
        name: &str,
        target: Option<String>,
        change: Redefinition,
    ) -> Result<(), NtStatus> {
        let name = name.to_uppercase();
        let mut defined = self.defined.write();
        let meanings = defined.entry(name.clone()).or_default();
        if !change.removes {
            meanings.insert(0, target.ok_or(NtStatus::INVALID_PARAMETER)?);
        } else {
            let is_gone = |meaning: &String| match &target {
                None => true,
                Some(target) if change.is_exact => meaning.eq_ignore_ascii_case(target),
                Some(target) => {
                    let start = meaning.get(..target.len());
                    start.is_some_and(|start| start.eq_ignore_ascii_case(target))
                }
            };
            let place = meanings.iter().position(is_gone);
            meanings.remove(place.ok_or(NtStatus::OBJECT_NAME_NOT_FOUND)?);
        }
        let own = self.named(&name).map(|drive| drive.device.clone());
        let links: Vec<String> = meanings.iter().cloned().chain(own).collect();
        if meanings.is_empty() {
            defined.remove(&name);
        }
        drop(defined);
        namespace.link(&global(&name), links);
        if let [letter @ b'A'..=b'Z', b':'] = name.as_bytes() {
            let presence = match change.removes {
                true => Presence::Left,
                false => Presence::Arrived,
            };
            following::announce(char::from(*letter), presence);
        }
        Ok(())
    }

    fn take_over(&self, mounts: &[Mount], namespace: &Namespace) -> Vec<(Arc<Drive>, Presence)> {
        let is_known =
            |drive: &Drive, mount: &Mount| drive.source == mount.source && drive.root() == mount.at;
        let mut plugged = self.plugged.write();
        let mut changes: Vec<_> = plugged
            .extract_if(.., |drive| {
                !mounts.iter().any(|mount| is_known(drive, mount))
            })
            .map(|drive| (drive, Presence::Left))
            .collect();
        for mount in mounts {
            if plugged.iter().any(|drive| is_known(drive, mount)) {
                continue;
            }
            let taken = |letter: char| {
                plugged.iter().any(|drive| drive.letter == letter)
                    || self.definition(&format!("{letter}:")).is_some()
            };
            let Some(letter) = (FIRST_FREE_LETTER..HOST_LETTER).find(|letter| !taken(*letter))
            else {
                break;
            };
            let number = self.next_number.fetch_add(1, Ordering::Relaxed);
            let drive = Drive::of_mount(letter, number, mount, &self.host.volume);
            let drive = Arc::new(drive);
            plugged.push(drive.clone());
            changes.push((drive, Presence::Arrived));
        }
        drop(plugged);
        for (drive, presence) in &changes {
            link(namespace, drive, *presence);
        }
        changes
    }

    pub(crate) fn kinds(&self) -> [u8; 32] {
        let mut kinds = [0; 32];
        let place = |letter: char| (letter as usize).checked_sub('A' as usize);
        for drive in self.all() {
            if let Some(kind) = place(drive.letter).and_then(|place| kinds.get_mut(place)) {
                *kind = drive.medium.code();
            }
        }
        for name in self.defined.read().keys() {
            if let [letter, b':'] = name.as_bytes()
                && let Some(kind) =
                    place(char::from(*letter)).and_then(|place| kinds.get_mut(place))
            {
                *kind = Medium::Fixed.code();
            }
        }
        kinds
    }

    pub(crate) fn add_to(&self, namespace: &Namespace) {
        for drive in self.all() {
            link(namespace, &drive, Presence::Arrived);
        }
    }
}

fn global(name: &str) -> String {
    format!("\\GLOBAL??\\{name}")
}

fn link(namespace: &Namespace, drive: &Drive, presence: Presence) {
    for name in [format!("{}:", drive.letter), drive.name.clone()] {
        let target = (presence == Presence::Arrived).then(|| drive.device.clone());
        namespace.link(&global(&name), target.into_iter().collect());
    }
}
