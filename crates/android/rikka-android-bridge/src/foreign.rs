use std::fs;
use std::path::{Path, PathBuf};

use rikka_android_elf::{Door, ExportKind, Interface, Library, Word, interface};

use crate::{Error, Result};

/// Where our files for ARM64 have to lie.
pub const FOLDER: &str = "/vendor/lib64/arm64";
pub(crate) const SYSTEM_FOLDER: &str = "/system/lib64/arm64";
pub(crate) const PROGRAM: &str = "program";
pub(crate) const CONFIGURATION: &str = "ld.config.txt";
const PUBLIC_LIBRARIES: &str = "/system/etc/public.libraries.txt";
const PACKAGE_LIBRARIES: &str = "/linkerconfig/apex.libraries.config.txt";
const DEFAULT: &str = "default";
const COMPILER_LIBRARIES: &str = "libclang_rt";

pub(crate) const STAND_IN: u16 = 0x5269;
pub(crate) const OWN: u16 = 0x526b;
pub(crate) const BEGIN: &str = "begin";
pub(crate) const BACK: &str = "back";
pub(crate) const ADOPTED: &str = "adopted";
const OBJECTS: &str = "objects";
const LEFT_OUT: [&str; 3] = [FIND_OBJECTS, OBJECTS, "__cfi_check"];
pub(crate) const FIND_OBJECTS: &str = "find_objects";

pub(crate) const IMPORTS: [&str; 9] = [
    "dlopen",
    "dlsym",
    "dlerror",
    "dlclose",
    "android_dlopen_ext",
    "android_create_namespace",
    "android_link_namespaces",
    "android_get_exported_namespace",
    "pthread_create",
];
const OWN_FUNCTIONS: [&str; 2] = [BACK, ADOPTED];

/// A file for the folder.
#[derive(Clone, Debug)]
pub struct File {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Makes the files a bridge needs beside those of Android, for the libraries
/// this process sees.
pub fn files() -> Result<Vec<File>> {
    let mut files = vec![
        File {
            name: PROGRAM.to_owned(),
            bytes: program()?,
        },
        File {
            name: CONFIGURATION.to_owned(),
            bytes: configuration(&read_text(PACKAGE_LIBRARIES)?).into_bytes(),
        },
    ];
    let public = public_libraries()?;
    for name in &public {
        if Path::new(SYSTEM_FOLDER).join(name).exists() {
            continue;
        }
        let Some(path) = find_library(name) else {
            tracing::warn!("no library has the public name {name}");
            continue;
        };
        let file = path.display().to_string();
        let bytes = fs::read(&path).map_err(|error| Error::Read(file.clone(), error))?;
        let mut interface = interface(&bytes).map_err(|error| Error::Image(file, error))?;
        interface.needs.retain(|needed| public.contains(needed));
        files.push(File {
            name: name.clone(),
            bytes: stand_in(name, &interface)?,
        });
    }
    Ok(files)
}

fn read_text(path: &str) -> Result<String> {
    fs::read_to_string(path).map_err(|error| Error::Read(path.to_owned(), error))
}

fn public_libraries() -> Result<Vec<String>> {
    let text = read_text(PUBLIC_LIBRARIES)?;
    let names = text
        .lines()
        .filter_map(|line| line.split_whitespace().next());
    let names =
        names.filter(|name| !name.starts_with('#') && !name.starts_with(COMPILER_LIBRARIES));
    Ok(names.map(str::to_owned).collect())
}

fn find_library(name: &str) -> Option<PathBuf> {
    let packages = fs::read_dir("/apex").ok()?.flatten();
    let folders = packages.map(|package| package.path());
    [PathBuf::from("/system")]
        .into_iter()
        .chain(folders)
        .map(|folder| folder.join("lib64").join(name))
        .find(|path| path.exists())
}

fn program() -> Result<Vec<u8>> {
    const TABLE: &str = "table";
    let imports = IMPORTS.map(|name| Word::Import(name.to_owned()));
    let own = OWN_FUNCTIONS.map(|name| Word::Address(name.to_owned()));
    Library::new(PROGRAM, Door::Halt(OWN))
        .needs("libdl.so")
        .needs("libdl_android.so")
        .needs("libc.so")
        .function_near(BEGIN, TABLE)
        .function(BACK, 0)
        .function(ADOPTED, 0)
        .object(TABLE, imports.into_iter().chain(own).collect())
        .program(BEGIN, format!("{SYSTEM_FOLDER}/linker64"))
        .write()
        .map_err(|error| Error::Image(PROGRAM.to_owned(), error))
}

fn stand_in(name: &str, interface: &Interface) -> Result<Vec<u8>> {
    const WORD: u64 = 8;
    let library = Library::new(name, Door::Halt(STAND_IN));
    let needs = interface.needs.iter();
    let mut library = needs.fold(library, |library, needed| library.needs(needed));
    let mut table = Vec::new();
    for export in &interface.exports {
        if LEFT_OUT.contains(&export.name.as_str()) {
            continue;
        }
        library = match export.kind {
            ExportKind::Function => library.function(&export.name, 0),
            ExportKind::Object => {
                let words = export.len.div_ceil(WORD).max(1);
                table.extend([
                    Word::Text(export.name.clone()),
                    Word::Address(export.name.clone()),
                    Word::Value(export.len),
                ]);
                library.object(&export.name, vec![Word::Value(0); words as usize])
            }
        };
    }
    if !table.is_empty() {
        table.push(Word::Value(0));
        library = library
            .object(OBJECTS, table)
            .function_near(FIND_OBJECTS, OBJECTS)
            .initializer(FIND_OBJECTS);
    }
    let library = library.write();
    library.map_err(|error| Error::Image(name.to_owned(), error))
}

fn configuration(packages: &str) -> String {
    let mut names: Vec<&str> = packages
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .collect();
    names.sort_unstable();
    names.dedup();
    let mut text = format!(
        "dir.arm64 = {FOLDER}/\n[arm64]\nadditional.namespaces = {}\n",
        names.join(",")
    );
    for name in [DEFAULT].into_iter().chain(names) {
        text += &format!(
            "namespace.{name}.isolated = false\n\
             namespace.{name}.visible = true\n\
             namespace.{name}.search.paths = {FOLDER}\n"
        );
        text += &match name {
            DEFAULT => format!("namespace.{name}.search.paths += {SYSTEM_FOLDER}\n"),
            _ => format!(
                "namespace.{name}.links = {DEFAULT}\n\
                 namespace.{name}.link.{DEFAULT}.allow_all_shared_libs = true\n"
            ),
        };
    }
    text
}
