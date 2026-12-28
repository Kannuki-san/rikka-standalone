use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use rikka_nt_files::DescriptorsBuilder;
use rikka_wim::{Blob, File, Hash, Image, ReparsePoint, Wim};

use crate::error::{Error, Result};
use crate::remote::Remote;
use crate::selection::Selection;

#[derive(Clone, Debug)]
pub(crate) struct Traits {
    pub(crate) attributes: u32,
    pub(crate) written: u64,
    pub(crate) streams: Vec<(String, Option<Hash>)>,
    pub(crate) reparse: Option<ReparsePoint>,
}

impl Traits {
    pub(crate) fn small(&self) -> impl Iterator<Item = Hash> {
        let streams = self.streams.iter().filter_map(|(_, hash)| *hash);
        streams.chain(self.reparse.as_ref().and_then(|point| point.data))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub(crate) path: PathBuf,
    pub(crate) other_names: Vec<PathBuf>,
    pub(crate) traits: Traits,
}

#[derive(Debug)]
pub(crate) struct Plan {
    pub(crate) folders: Vec<Target>,
    pub(crate) links: Vec<Target>,
    pub(crate) empty: Vec<Target>,
    pub(crate) files: HashMap<Hash, Vec<Target>>,
    pub(crate) blobs: Vec<Blob>,
    pub(crate) descriptors: DescriptorsBuilder,
    pub(crate) bytes: u64,
}

struct Planner<'a> {
    selection: &'a Selection,
    plan: Plan,
    named: BTreeMap<u64, (Option<Hash>, Target)>,
}

fn is_name(name: &str) -> bool {
    !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\\', '\0'])
}

impl Planner<'_> {
    fn add(&mut self, file: File, folder: &Path, shown: &str) -> Result<()> {
        if !is_name(&file.name) {
            return Err(rikka_wim::Error::Damaged("a name of a file").into());
        }
        let shown = format!("{shown}\\{}", file.name);
        if !self.selection.keeps(&shown, file.is_directory()) {
            return Ok(());
        }
        let path = folder.join(&file.name);
        if let Some(descriptor) = file.security {
            self.plan.descriptors.add(&shown, descriptor);
        }
        let is_directory = file.is_directory();
        let target = Target {
            path: path.clone(),
            other_names: Vec::new(),
            traits: Traits {
                attributes: file.attributes,
                written: file.written,
                streams: file.streams,
                reparse: file.reparse,
            },
        };
        let is_link = |point: &ReparsePoint| crate::links::is_link(point.tag);
        if file.reparse.as_ref().is_some_and(is_link) {
            self.plan.links.push(target);
        } else if is_directory {
            self.plan.folders.push(target);
            for child in file.children {
                self.add(child, &path, &shown)?;
            }
        } else if file.link_group == 0 {
            self.add_file(file.contents, target);
        } else {
            match self.named.get_mut(&file.link_group) {
                Some((contents, known)) if *contents == file.contents => {
                    known.other_names.push(path);
                }
                Some(_) => self.add_file(file.contents, target),
                None => {
                    self.named.insert(file.link_group, (file.contents, target));
                }
            }
        }
        Ok(())
    }

    fn add_file(&mut self, contents: Option<Hash>, target: Target) {
        match contents {
            Some(hash) => self.plan.files.entry(hash).or_default().push(target),
            None => self.plan.empty.push(target),
        }
    }
}

impl Plan {
    pub(crate) fn new(image: Image, wim: &Wim<Remote>, selection: &Selection) -> Result<Self> {
        let mut planner = Planner {
            selection,
            named: BTreeMap::new(),
            plan: Self {
                folders: Vec::new(),
                links: Vec::new(),
                empty: Vec::new(),
                files: HashMap::new(),
                blobs: Vec::new(),
                descriptors: DescriptorsBuilder::new(image.descriptors),
                bytes: 0,
            },
        };
        if let Some(descriptor) = image.root.security {
            planner.plan.descriptors.add("", descriptor);
        }
        for file in image.root.children {
            planner.add(file, Path::new(""), "")?;
        }
        for (contents, target) in std::mem::take(&mut planner.named).into_values() {
            planner.add_file(contents, target);
        }
        let mut plan = planner.plan;
        for (hash, targets) in &plan.files {
            let missing = Error::Image(rikka_wim::Error::Damaged("contents of a file are missing"));
            let blob = wim.blob(hash).ok_or(missing)?;
            plan.bytes += blob.len * targets.len() as u64;
            plan.blobs.push(*blob);
        }
        Ok(plan)
    }

    pub(crate) fn present_bytes(&self, drive: &Path) -> u64 {
        if !drive.exists() {
            return 0;
        }
        let targets = self.blobs.iter().flat_map(|blob| {
            let targets = self.files[&blob.hash].iter();
            targets.map(move |target| (drive.join(&target.path), blob.len))
        });
        targets
            .filter(|(path, len)| path.metadata().is_ok_and(|known| known.len() == *len))
            .map(|(_, len)| len)
            .sum()
    }
}
