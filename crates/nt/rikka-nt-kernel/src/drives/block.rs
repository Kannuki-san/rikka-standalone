use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Disk {
    pub(crate) name: String,
    pub(crate) part: Option<String>,
}

fn is_real(name: &str) -> bool {
    !["loop", "ram", "zram", "dm-", "md"]
        .iter()
        .any(|start| name.starts_with(start))
}

impl Disk {
    pub(crate) fn holding(source: &str) -> Option<Self> {
        let file = fs::canonicalize(source).ok()?;
        let name = file.strip_prefix("/dev").ok()?.to_str()?.replace('/', "!");
        let folder = fs::canonicalize(Path::new("/sys/class/block").join(&name)).ok()?;
        if !folder.join("partition").exists() {
            return Some(Self { name, part: None });
        }
        let whole = folder.parent()?.file_name()?.to_str()?.to_owned();
        Some(Self {
            name: whole,
            part: Some(name),
        })
    }

    pub(crate) fn all() -> Vec<Self> {
        let folders = fs::read_dir("/sys/block").into_iter().flatten().flatten();
        let mut names: Vec<String> = folders
            .filter_map(|folder| folder.file_name().into_string().ok())
            .filter(|name| is_real(name) && !name.starts_with("sr"))
            .collect();
        let is_first = |name: &String| (name.starts_with("sd"), name.clone());
        names.sort_by_key(is_first);
        names
            .into_iter()
            .map(|name| Self { name, part: None })
            .collect()
    }

    pub(crate) fn number(&self) -> Option<u32> {
        let position = Self::all().iter().position(|disk| disk.name == self.name);
        position.map(|position| position as u32)
    }

    fn folder(&self) -> PathBuf {
        Path::new("/sys/block").join(&self.name)
    }

    pub(crate) fn text(&self, name: &str) -> Option<String> {
        let text = fs::read_to_string(self.folder().join(name)).ok()?;
        Some(text.trim().to_owned()).filter(|text| !text.is_empty())
    }

    pub(crate) fn count(&self, name: &str) -> Option<u64> {
        self.text(name)?.parse().ok()
    }

    pub(crate) fn is_optical(&self) -> bool {
        self.name.starts_with("sr")
    }

    pub(crate) fn is_removable(&self) -> bool {
        self.count("removable") == Some(1) || self.is_on_usb()
    }

    pub(crate) fn is_on_usb(&self) -> bool {
        fs::canonicalize(self.folder()).is_ok_and(|folder| {
            folder
                .components()
                .any(|part| part.as_os_str().to_string_lossy().starts_with("usb"))
        })
    }

    pub(crate) fn is_nvme(&self) -> bool {
        self.name.starts_with("nvme")
    }

    pub(crate) fn sectors(&self) -> u64 {
        self.count("size").unwrap_or(0)
    }

    pub(crate) fn parts(&self) -> Vec<Part> {
        let folders = fs::read_dir(self.folder()).into_iter().flatten().flatten();
        let mut parts: Vec<Part> = folders
            .filter_map(|folder| {
                let name = folder.file_name().into_string().ok()?;
                let count = |file: &str| {
                    let text = fs::read_to_string(folder.path().join(file)).ok()?;
                    text.trim().parse().ok()
                };
                Some(Part {
                    number: count("partition")? as u32,
                    start: count("start")?,
                    sectors: count("size")?,
                    name,
                })
            })
            .collect();
        parts.sort_by_key(|part| part.number);
        parts
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) name: String,
    pub(crate) number: u32,
    pub(crate) start: u64,
    pub(crate) sectors: u64,
}
