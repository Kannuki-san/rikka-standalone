use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rikka_nt_files::person_name;

use crate::installation::Setting;
use crate::security::Sid;
use crate::session::SharedFolder;
use crate::text::to_utf16_bytes;
use crate::volume::Volume;
use crate::{Error, Result};
use rikka_nt_layers::Layers;

const STRING: u32 = 1;
const EXPANDABLE_STRING: u32 = 2;
const BINARY: u32 = 3;
const NUMBER: u32 = 4;
const SETTINGS: &str = "NTUSER.DAT";
const WINDOWS_NT: &str = "\\REGISTRY\\MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";

#[derive(Debug)]
pub(crate) struct Profile {
    pub(crate) name: String,
    pub(crate) settings: PathBuf,
}

fn copy(layers: &Layers, from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in layers.entries(from)? {
        let to = to.join(&entry.name);
        let kind = fs::symlink_metadata(&entry.place)?;
        if kind.is_dir() {
            copy(layers, &from.join(&entry.name), &to)?;
        } else if kind.is_file() {
            fs::copy(&entry.place, &to)?;
        }
    }
    Ok(())
}

impl Profile {
    pub(crate) fn prepare(volume: &Volume) -> Result<Self> {
        let name = person_name();
        let home = volume.resolve(&format!("Users\\{name}"));
        if !home.exists() {
            let fresh = home.with_extension(format!("new-{}", std::process::id()));
            let layers = volume.layers();
            let made = layers
                .prepare(&home)
                .map_err(Into::into)
                .and_then(|()| copy(layers, &volume.resolve("Users\\Default"), &fresh))
                .and_then(|()| fs::rename(&fresh, &home));
            match made {
                Err(source) if !home.exists() => return Err(Error::Read { path: home, source }),
                Err(_) => {
                    let _ = fs::remove_dir_all(&fresh);
                }
                Ok(()) => {}
            }
        }
        Ok(Self {
            name,
            settings: home.join(SETTINGS),
        })
    }

    pub(crate) fn share(&self, volume: &Volume, folders: &[SharedFolder]) {
        let home = volume.resolve(&format!("Users\\{}", self.name));
        for SharedFolder { name, folder } in folders {
            let place = home.join(name);
            if fs::read_link(&place).is_ok_and(|target| target == *folder) || !folder.is_dir() {
                continue;
            }
            let cleared = match fs::symlink_metadata(&place) {
                Ok(known) if known.is_symlink() => fs::remove_file(&place),
                Ok(_) => fs::remove_dir(&place),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            };
            let linked = cleared.and_then(|()| std::os::unix::fs::symlink(folder, &place));
            if let Err(error) = linked {
                tracing::info!(name, %error, "folder is not shared");
            }
        }
    }

    pub(crate) fn environment(&self) -> Vec<(&'static str, String)> {
        let home = format!("C:\\Users\\{}", self.name);
        let below = |path: &str| format!("{home}\\{path}");
        vec![
            ("APPDATA", below("AppData\\Roaming")),
            ("HOMEDRIVE", "C:".to_owned()),
            ("HOMEPATH", format!("\\Users\\{}", self.name)),
            ("LOCALAPPDATA", below("AppData\\Local")),
            ("TEMP", below("AppData\\Local\\Temp")),
            ("TMP", below("AppData\\Local\\Temp")),
            ("USERNAME", self.name.clone()),
            ("USERPROFILE", home),
        ]
    }

    pub(crate) fn registry_values(&self, person: &Sid) -> Vec<Setting> {
        let account = person.to_text();
        let list = format!("{WINDOWS_NT}\\ProfileList\\{account}");
        let session = format!("\\REGISTRY\\USER\\{account}\\Volatile Environment");
        let text = |text: &str| to_utf16_bytes(&format!("{text}\0"));
        let home = format!("C:\\Users\\{}", self.name);
        let mut values = vec![
            (
                list.clone(),
                "ProfileImagePath".to_owned(),
                EXPANDABLE_STRING,
                text(&home),
            ),
            (list.clone(), "Sid".to_owned(), BINARY, person.to_bytes()),
            (
                WINDOWS_NT.to_owned(),
                "RegisteredOwner".to_owned(),
                STRING,
                text(&self.name),
            ),
        ];
        for name in ["Flags", "State"] {
            values.push((list.clone(), name.to_owned(), NUMBER, vec![0; 4]));
        }
        values.push((
            format!("{WINDOWS_NT}\\ProfileService\\References\\{account}"),
            "RefCount".to_owned(),
            NUMBER,
            1_u32.to_le_bytes().to_vec(),
        ));
        for (name, value) in self.environment() {
            if !matches!(name, "TEMP" | "TMP") {
                values.push((session.clone(), name.to_owned(), STRING, text(&value)));
            }
        }
        values
    }
}
