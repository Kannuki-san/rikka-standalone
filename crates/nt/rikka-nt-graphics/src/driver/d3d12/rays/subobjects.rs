use std::collections::HashMap;
use std::hash::BuildHasher as _;
use std::sync::{Arc, Weak};

use rikka_nt_kernel::subsystem::{Argument, User};
use rikka_nt_shader::Library;
use rikka_sync::Mutex;
use rustc_hash::FxBuildHasher;

use super::objects::StateObject;
use crate::driver::d3d12::root::RootSignature;
use crate::driver::signature::read_code;
use crate::driver::slot::Slot;
use crate::gpu::Error;
use crate::kmt::structures;

structures! {
    CreateObject {
        kind: u32,
        count: u32,
        subobjects: u64,
    }
    Subobject {
        kind: u32,
        padding: u32,
        description: u64,
    }
    Exporter {
        from: u64,
        count: u32,
        padding: u32,
        exports: u64,
    }
    ExportNames {
        name: u64,
        renamed: u64,
        flags: u32,
        end: u32,
    }
    Summary {
        count: u32,
        padding: u32,
        nodes: u64,
        flags: u32,
        end: u32,
    }
    SummaryNode {
        name: u64,
        mangled: u64,
        count: u32,
        padding: u32,
        subobjects: u64,
        flags: u32,
        end: u32,
    }
    GroupDescription {
        name: u64,
        kind: u32,
        padding: u32,
        any: u64,
        closest: u64,
        intersection: u64,
        flags: u32,
        end: u32,
    }
}

mod kind {
    pub(super) const CONFIG: u32 = 0;
    pub(super) const GLOBAL_ROOT: u32 = 1;
    pub(super) const LOCAL_ROOT: u32 = 2;
    pub(super) const LIBRARY: u32 = 5;
    pub(super) const COLLECTION: u32 = 6;
    pub(super) const SHADER_CONFIG: u32 = 9;
    pub(super) const PIPELINE_CONFIG: u32 = 10;
    pub(super) const HIT_GROUP: u32 = 11;
    pub(super) const SUMMARY: u32 = 0x10_0000;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Config {
    pub(super) payload_len: Option<u32>,
    pub(super) attribute_len: u32,
    pub(super) depth: Option<u32>,
    pub(super) flags: u32,
}

impl Config {
    pub(super) fn complete(&mut self, other: &Self) {
        if self.payload_len.is_none() {
            self.payload_len = other.payload_len;
            self.attribute_len = other.attribute_len;
        }
        if self.depth.is_none() {
            self.depth = other.depth;
            self.flags = other.flags;
        }
    }
}

#[derive(Debug)]
pub(super) struct Exported {
    pub(super) names: [String; 2],
    pub(super) library: Arc<Library>,
    pub(super) function: String,
    pub(super) global: Option<&'static RootSignature>,
    pub(super) local: Option<&'static RootSignature>,
}

#[derive(Clone, Debug)]
pub(super) struct HitGroup {
    pub(super) name: String,
    pub(super) is_procedural: bool,
    pub(super) any: Option<String>,
    pub(super) closest: Option<String>,
    pub(super) intersection: Option<String>,
}

#[derive(Debug)]
pub(super) struct Taken {
    pub(super) object: &'static StateObject,
    pub(super) names: Vec<(String, String)>,
}

#[derive(Debug, Default)]
pub(super) struct Described {
    pub(super) is_collection: bool,
    pub(super) allows_additions: bool,
    pub(super) shaders: Vec<Exported>,
    pub(super) groups: Vec<HitGroup>,
    pub(super) taken: Vec<Taken>,
    pub(super) config: Config,
    pub(super) global: Option<&'static RootSignature>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Roots {
    global: Option<&'static RootSignature>,
    local: Option<&'static RootSignature>,
}

fn text(at: u64) -> Result<Option<String>, Error> {
    let at = User::<u16>::new(at);
    let text = at.given().map(User::read_text).transpose()?;
    Ok(text.map(|text| text.trim_start_matches('\u{1}').to_owned()))
}

fn root_at(description: u64) -> Result<Option<&'static RootSignature>, Error> {
    let handle = User::<u64>::new(description).read()?;
    Ok(Slot::<RootSignature>::from_raw(handle).get())
}

fn library(at: u64) -> Result<Arc<Library>, Error> {
    static KNOWN: Mutex<Option<HashMap<u64, Weak<Library>, FxBuildHasher>>> = Mutex::new(None);
    let code = read_code(User::new(at))?;
    let hash = FxBuildHasher.hash_one(&code);
    let find = || KNOWN.lock().as_ref()?.get(&hash)?.upgrade();
    if let Some(known) = find() {
        return Ok(known);
    }
    let read = Arc::new(Library::read(&code)?);
    let mut known = KNOWN.lock();
    let known = known.get_or_insert_default();
    known.retain(|_, library| library.strong_count() > 0);
    known.insert(hash, Arc::downgrade(&read));
    Ok(read)
}

fn export_names(exporter: &Exporter) -> Result<Vec<(String, String)>, Error> {
    let exports = User::<ExportNames>::new(exporter.exports);
    let mut names = Vec::new();
    for index in 0..exporter.count as usize {
        let export = exports.at(index).read()?;
        let Some(name) = text(export.name)? else {
            continue;
        };
        let old = text(export.renamed)?.unwrap_or_else(|| name.clone());
        names.push((name, old));
    }
    Ok(names)
}

fn associations(summary: &Summary) -> Result<Vec<([String; 2], Roots)>, Error> {
    let nodes = User::<SummaryNode>::new(summary.nodes);
    let mut all = Vec::new();
    for index in 0..summary.count as usize {
        let node = nodes.at(index).read()?;
        let mut roots = Roots::default();
        let subobjects = User::<u64>::new(node.subobjects);
        for index in 0..node.count as usize {
            let subobject = User::<Subobject>::new(subobjects.at(index).read()?).read()?;
            match subobject.kind {
                kind::GLOBAL_ROOT => roots.global = root_at(subobject.description)?,
                kind::LOCAL_ROOT => roots.local = root_at(subobject.description)?,
                _ => {}
            }
        }
        let names = [node.name, node.mangled];
        let [name, mangled] = names.map(|at| text(at).map(Option::unwrap_or_default));
        all.push(([name?, mangled?], roots));
    }
    Ok(all)
}

impl Described {
    pub(super) fn read(request: &CreateObject) -> Result<Self, Error> {
        const COLLECTION: u32 = 0;
        const ALLOWS_ADDITIONS: u32 = 4;
        let mut described = Self {
            is_collection: request.kind == COLLECTION,
            ..Self::default()
        };
        let mut libraries = Vec::new();
        let mut associated = Vec::new();
        let subobjects = User::<Subobject>::new(request.subobjects);
        for index in 0..request.count as usize {
            let Subobject {
                kind, description, ..
            } = subobjects.at(index).read()?;
            let words = User::<u32>::new(description);
            match kind {
                kind::CONFIG => {
                    described.allows_additions = words.read()? & ALLOWS_ADDITIONS != 0;
                }
                kind::GLOBAL_ROOT => described.global = root_at(description)?,
                kind::LIBRARY => {
                    let exporter = User::<Exporter>::new(description).read()?;
                    libraries.push((library(exporter.from)?, export_names(&exporter)?));
                }
                kind::COLLECTION => {
                    let exporter = User::<Exporter>::new(description).read()?;
                    if let Some(object) = Slot::from_raw(exporter.from).get() {
                        let names = export_names(&exporter)?;
                        described.taken.push(Taken { object, names });
                    }
                }
                kind::SHADER_CONFIG => {
                    described.config.payload_len = Some(words.read()?);
                    described.config.attribute_len = words.at(1).read()?;
                }
                kind::PIPELINE_CONFIG => {
                    described.config.depth = Some(words.read()?);
                    described.config.flags = words.at(1).read()?;
                }
                kind::HIT_GROUP => {
                    let group = User::<GroupDescription>::new(description).read()?;
                    described.groups.push(HitGroup {
                        name: text(group.name)?.unwrap_or_default(),
                        is_procedural: group.kind != 0,
                        any: text(group.any)?,
                        closest: text(group.closest)?,
                        intersection: text(group.intersection)?,
                    });
                }
                kind::SUMMARY => {
                    let summary = User::<Summary>::new(description).read()?;
                    associated.extend(associations(&summary)?);
                }
                _ => {}
            }
        }
        for (library, names) in libraries {
            described.export(&library, names, &associated);
        }
        tracing::debug!(?described, "state object");
        Ok(described)
    }

    fn export(
        &mut self,
        library: &Arc<Library>,
        names: Vec<(String, String)>,
        associated: &[([String; 2], Roots)],
    ) {
        let names = if names.is_empty() {
            let all = library.names();
            all.map(|name| (name.to_owned(), name.to_owned())).collect()
        } else {
            names
        };
        for (name, function) in names {
            if library.stage(&function).is_none() {
                continue;
            }
            let is_same = |(names, _): &&([String; 2], Roots)| {
                names.contains(&name) || library.is_same(&names[1], &name)
            };
            let found = associated.iter().find(is_same);
            let roots = found.map(|(_, roots)| *roots).unwrap_or_default();
            let names =
                found.map_or_else(|| [name.clone(), name.clone()], |(names, _)| names.clone());
            self.shaders.push(Exported {
                names,
                library: library.clone(),
                function,
                global: roots.global.or(self.global),
                local: roots.local,
            });
        }
    }
}
