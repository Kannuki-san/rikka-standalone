use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use rand::RngExt as _;
use rikka_android_content::{Asking, Cell, Provider, Refusal, Table};
use rikka_android_types::{Bundle, Uri, Variant};
use rikka_format::numbered_name;
use rikka_fs::rename_new;
use rikka_mime::Database;
use rikka_sync::Mutex;
use serde::{Deserialize, Serialize};

use crate::System;
use crate::store::Store;
use crate::uri_grants::{READ, WRITE};

pub(crate) const AUTHORITY: &str = "sh.rikka.documents";
const FOLDER_TYPE: &str = "vnd.android.document/directory";
const COLUMNS: [&str; 6] = [
    "document_id",
    "mime_type",
    "_display_name",
    "last_modified",
    "flags",
    "_size",
];
const SUPPORTS_WRITE: i64 = 1 << 1;
const SUPPORTS_DELETE: i64 = 1 << 2;
const SUPPORTS_CREATE: i64 = 1 << 3;
const SUPPORTS_RENAME: i64 = 1 << 6;
const SUPPORTS_COPY: i64 = 1 << 7;
const SUPPORTS_MOVE: i64 = 1 << 8;
const SUPPORTS_REMOVE: i64 = 1 << 10;
const URI_CLASS: &str = "android.net.Uri";
const URI: &str = "uri";
const TARGET: &str = "android.content.extra.TARGET_URI";
const PARENT: &str = "parentUri";
const NAME: &str = "_display_name";
const TYPE: &str = "mime_type";

const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'_')
    .remove(b'-')
    .remove(b'!')
    .remove(b'.')
    .remove(b'~')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')')
    .remove(b'*');

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Shared {
    path: PathBuf,
    is_kept: bool,
}

#[derive(Debug)]
pub(crate) struct Documents {
    store: Store,
    shared: Mutex<BTreeMap<String, Shared>>,
    types: Database,
}

fn encode(text: &str) -> String {
    utf8_percent_encode(text, ESCAPED).to_string()
}

fn missing(what: impl ToString) -> Refusal {
    Refusal::NotFound(what.to_string())
}

impl Documents {
    pub(crate) fn load(file: PathBuf) -> crate::Result<Self> {
        let (store, shared) = Store::open(file)?;
        Ok(Self {
            store,
            shared: Mutex::new(shared),
            types: Database::load(),
        })
    }

    fn save(&self, shared: &BTreeMap<String, Shared>) {
        let kept: BTreeMap<_, _> = shared.iter().filter(|(_, shared)| shared.is_kept).collect();
        self.store.keep(&kept);
    }

    fn key(&self, path: &Path) -> String {
        let mut shared = self.shared.lock();
        if let Some((key, _)) = shared.iter().find(|(_, known)| known.path == path) {
            return key.clone();
        }
        let key = format!("{:032x}", rand::rng().random::<u128>());
        let path = path.to_owned();
        shared.insert(
            key.clone(),
            Shared {
                path,
                is_kept: false,
            },
        );
        key
    }

    pub(crate) fn address_of(&self, path: &Path) -> Uri {
        Uri(format!("content://{AUTHORITY}/document/{}", self.key(path)))
    }

    pub(crate) fn tree_address_of(&self, path: &Path) -> Uri {
        Uri(format!("content://{AUTHORITY}/tree/{}", self.key(path)))
    }

    pub(crate) fn keep(&self, address: &Uri) {
        let Some(place) = Place::parse(address) else {
            return;
        };
        let key = place.root();
        let mut shared = self.shared.lock();
        if let Some(known) = shared.get_mut(key) {
            known.is_kept = true;
            self.save(&shared);
        }
    }

    pub(crate) fn path_of(&self, address: &Uri) -> Option<PathBuf> {
        self.path(&Place::parse(address)?.document)
    }

    fn path(&self, document: &str) -> Option<PathBuf> {
        let (key, below) = document.split_once('/').unwrap_or((document, ""));
        let below = Path::new(below);
        let is_plain = below
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        let root = self.shared.lock().get(key)?.path.clone();
        is_plain.then(|| match below.as_os_str().is_empty() {
            true => root,
            false => root.join(below),
        })
    }

    pub(crate) fn type_of(&self, path: &Path) -> String {
        match path.is_dir() {
            true => FOLDER_TYPE.to_owned(),
            false => self.types.for_file(path).as_str().to_owned(),
        }
    }

    fn make<T>(
        &self,
        folder: &Path,
        name: &str,
        kind: &str,
        make: impl Fn(&Path) -> io::Result<T>,
    ) -> Result<PathBuf, Refusal> {
        let is_name = !name.is_empty() && !name.contains('/') && name != "." && name != "..";
        if !is_name {
            return Err(Refusal::Invalid(format!("{name} is no name for a file")));
        }
        let mut name = name.to_owned();
        let is_folder = kind == FOLDER_TYPE;
        let globs = self.types.globs_for(kind);
        let has_ending = Path::new(&name).extension().is_some();
        if !is_folder
            && !has_ending
            && let Some(ending) = globs.first().and_then(|glob| glob.strip_prefix('*'))
        {
            name.push_str(ending);
        }
        let numbered = |number| match is_folder {
            true => format!("{name} ({number})"),
            false => numbered_name(&name, number),
        };
        let mut names = std::iter::once(name.clone()).chain((1..).map(numbered));
        loop {
            let name = names.next().ok_or_else(|| missing("no free name"))?;
            let path = folder.join(name);
            match make(&path) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                made => return made.map(|_| path).map_err(missing),
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Place {
    tree: Option<String>,
    document: String,
    wants_children: bool,
}

impl Place {
    fn parse(address: &Uri) -> Option<Self> {
        if address.authority() != Some(AUTHORITY) {
            return None;
        }
        let path = address.path()?.trim_matches('/');
        let parts = path.split('/').map(|part| {
            let part = percent_decode_str(part).decode_utf8();
            part.map(|part| part.into_owned()).ok()
        });
        let parts: Vec<_> = parts.collect::<Option<_>>()?;
        let parts: Vec<_> = parts.iter().map(String::as_str).collect();
        let place = |tree: Option<&str>, document: &str, wants_children| Self {
            tree: tree.map(str::to_owned),
            document: document.to_owned(),
            wants_children,
        };
        let place = match parts.as_slice() {
            ["document", document] => place(None, document, false),
            ["tree", tree] => place(Some(tree), tree, false),
            ["tree", tree, "document", document] => place(Some(tree), document, false),
            ["tree", tree, "document", document, "children"] => place(Some(tree), document, true),
            _ => return None,
        };
        let is_inside = place.tree.as_ref().is_none_or(|tree| {
            let rest = place.document.strip_prefix(tree.as_str());
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        });
        is_inside.then_some(place)
    }

    fn root(&self) -> &str {
        self.document.split('/').next().unwrap_or_default()
    }

    fn address_of(&self, document: &str) -> Uri {
        let document = encode(document);
        Uri(match &self.tree {
            Some(tree) => format!(
                "content://{AUTHORITY}/tree/{}/document/{document}",
                encode(tree)
            ),
            None => format!("content://{AUTHORITY}/document/{document}"),
        })
    }

    fn child(&self, name: &str) -> String {
        format!("{}/{name}", self.document)
    }

    fn parent(&self) -> Option<&str> {
        self.document.rsplit_once('/').map(|(parent, _)| parent)
    }
}

pub(crate) struct DocumentsProvider(pub(crate) Arc<System>);

impl DocumentsProvider {
    fn place(
        &self,
        asking: &Asking,
        address: &Uri,
        modes: i32,
    ) -> Result<(Place, PathBuf), Refusal> {
        let place = Place::parse(address).ok_or_else(|| missing(&address.0))?;
        if !self.0.may_open(address, asking.caller.user, modes) {
            return Err(Refusal::Forbidden(format!(
                "no permission for {}",
                address.0
            )));
        }
        let path = self.0.documents.path(&place.document);
        Ok((place, path.ok_or_else(|| missing(&address.0))?))
    }

    fn describe(&self, table: &mut Table, document: &str, path: &Path) {
        let Ok(about) = fs::metadata(path) else {
            return;
        };
        let is_below = document.contains('/');
        let mut flags = if about.is_dir() { 0 } else { SUPPORTS_COPY };
        if !about.permissions().readonly() {
            flags |= match about.is_dir() {
                true => SUPPORTS_CREATE,
                false => SUPPORTS_WRITE,
            };
            flags |= SUPPORTS_DELETE | SUPPORTS_RENAME;
            if is_below {
                flags |= SUPPORTS_MOVE | SUPPORTS_REMOVE;
            }
        }
        let modified = about.modified().ok();
        let modified = modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
        table.add(|column| match column {
            "document_id" => document.into(),
            TYPE => self.0.documents.type_of(path).into(),
            NAME => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .into(),
            "last_modified" => modified.map(|since| since.as_millis() as i64).into(),
            "flags" => flags.into(),
            "_size" if !about.is_dir() => (about.len() as i64).into(),
            _ => Cell::Null,
        });
    }

    fn create(&self, place: &Place, folder: &Path, extras: &Bundle) -> Result<Uri, Refusal> {
        let kind = extras.text(TYPE).unwrap_or_default();
        let name = extras.text(NAME).unwrap_or_default();
        let documents = &self.0.documents;
        let path = documents.make(folder, &name, &kind, |path| match kind == FOLDER_TYPE {
            true => fs::create_dir(path),
            false => File::create_new(path).map(drop),
        })?;
        Ok(place.address_of(&place.child(&name_of(&path))))
    }

    fn rename(&self, place: &Place, path: &Path, extras: &Bundle) -> Result<Uri, Refusal> {
        let name = extras.text(NAME).unwrap_or_default();
        let folder = path.parent().ok_or_else(|| missing("no folder"))?;
        let kind = self.0.documents.type_of(path);
        let documents = &self.0.documents;
        let to = documents.make(folder, &name, &kind, |to| rename_new(path, to))?;
        match place.parent() {
            Some(parent) => Ok(place.address_of(&format!("{parent}/{}", name_of(&to)))),
            None => {
                let mut shared = documents.shared.lock();
                if let Some(renamed) = shared.get_mut(&place.document) {
                    renamed.path = to;
                    documents.save(&shared);
                }
                Ok(place.address_of(&place.document))
            }
        }
    }

    fn transfer(
        &self,
        asking: &Asking,
        path: &Path,
        extras: &Bundle,
        is_move: bool,
    ) -> Result<Uri, Refusal> {
        let target = extras.parcelable::<Uri>(TARGET);
        let target = target.ok_or_else(|| Refusal::Invalid("target is missing".to_owned()))?;
        let (place, folder) = self.place(asking, &target, WRITE)?;
        let kind = self.0.documents.type_of(path);
        let documents = &self.0.documents;
        let to = documents.make(&folder, &name_of(path), &kind, |to| match is_move {
            true => move_new(path, to),
            false => copy_new(path, to),
        })?;
        Ok(place.address_of(&place.child(&name_of(&to))))
    }
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn copy_new(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = File::open(from)?;
    let mut copy = File::create_new(to)?;
    io::copy(&mut source, &mut copy)
        .map(drop)
        .inspect_err(|_| drop(fs::remove_file(to)))
}

fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    match rename_new(from, to) {
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices && from.is_file() => {
            copy_new(from, to)?;
            fs::remove_file(from)
        }
        moved => moved,
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path)?.is_dir() {
        true => fs::remove_dir_all(path),
        false => fs::remove_file(path),
    }
}

fn with_address(address: &Uri) -> Bundle {
    Bundle::new().with(URI, Variant::parcelable(URI_CLASS, address))
}

impl Provider for DocumentsProvider {
    fn query(
        &self,
        asking: &Asking,
        address: &Uri,
        columns: Option<&[String]>,
        _: Option<&Bundle>,
    ) -> Result<Table, Refusal> {
        let (place, path) = self.place(asking, address, READ)?;
        let mut table = match columns {
            Some(columns) => Table::new(columns.iter().cloned()),
            None => Table::new(COLUMNS),
        };
        if !place.wants_children {
            self.describe(&mut table, &place.document, &path);
            return Ok(table);
        }
        for entry in fs::read_dir(&path).map_err(missing)?.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                self.describe(&mut table, &place.child(name), &entry.path());
            }
        }
        Ok(table)
    }

    fn kind(&self, _: &Asking, address: &Uri) -> Result<Option<String>, Refusal> {
        let path = self.0.documents.path_of(address);
        Ok(path
            .filter(|path| path.exists())
            .map(|path| self.0.documents.type_of(&path)))
    }

    fn open(&self, asking: &Asking, address: &Uri, mode: &str) -> Result<OwnedFd, Refusal> {
        let has = |letter| mode.contains(letter);
        let modes = if has('r') { READ } else { 0 } | if has('w') { WRITE } else { 0 };
        let (_, path) = self.place(asking, address, modes)?;
        let file = OpenOptions::new()
            .read(has('r'))
            .write(has('w'))
            .truncate(has('t'))
            .append(has('a'))
            .open(path);
        file.map(OwnedFd::from).map_err(missing)
    }

    fn delete(&self, asking: &Asking, address: &Uri) -> Result<i32, Refusal> {
        let (_, path) = self.place(asking, address, WRITE)?;
        remove(&path).map_err(missing)?;
        Ok(1)
    }

    fn call(
        &self,
        asking: &Asking,
        method: &str,
        _: Option<&str>,
        extras: Option<&Bundle>,
    ) -> Result<Option<Bundle>, Refusal> {
        let nothing = Bundle::new();
        let extras = extras.unwrap_or(&nothing);
        let given = |name: &str| {
            let address = extras.parcelable::<Uri>(name);
            address.ok_or_else(|| Refusal::Invalid(format!("{name} is missing")))
        };
        let address = given(URI)?;
        let made = match method {
            "android:createDocument" => {
                let (place, path) = self.place(asking, &address, WRITE)?;
                self.create(&place, &path, extras)?
            }
            "android:renameDocument" => {
                let (place, path) = self.place(asking, &address, WRITE)?;
                self.rename(&place, &path, extras)?
            }
            "android:copyDocument" => {
                let (_, path) = self.place(asking, &address, READ)?;
                self.transfer(asking, &path, extras, false)?
            }
            "android:moveDocument" => {
                let (_, path) = self.place(asking, &address, WRITE)?;
                self.transfer(asking, &path, extras, true)?
            }
            "android:deleteDocument" | "android:removeDocument" => {
                let (_, path) = self.place(asking, &address, WRITE)?;
                remove(&path).map_err(missing)?;
                return Ok(Some(nothing));
            }
            "android:isChildDocument" => {
                let (parent, child) = match extras.parcelable::<Uri>(PARENT) {
                    Some(parent) => (parent, address),
                    None => (address, given(TARGET)?),
                };
                let (Some(parent), Some(child)) = (Place::parse(&parent), Place::parse(&child))
                else {
                    return Ok(Some(nothing));
                };
                let rest = child.document.strip_prefix(&parent.document);
                let is_child = rest.is_some_and(|rest| rest.starts_with('/'));
                return Ok(Some(Bundle::new().with("result", Variant::Bool(is_child))));
            }
            _ => return Err(Refusal::Unsupported),
        };
        Ok(Some(with_address(&made)))
    }
}
