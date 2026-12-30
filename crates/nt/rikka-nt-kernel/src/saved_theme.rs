use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Seek, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::access::Descriptor;
use crate::objects::{Object, Section, SectionContents};
use crate::session::Session;
use crate::subsystem::ObjectRef;

const MAGIC: [u8; 8] = *b"RKTHM\x01\0\0";
const SETTINGS: [&str; 2] = [
    "Software\\Microsoft\\Windows\\CurrentVersion\\ThemeManager",
    "Control Panel\\Accessibility\\HighContrast",
];
const LIBRARIES: [&str; 2] = [
    "Windows\\System32\\uxinit.dll",
    "Windows\\System32\\uxtheme.dll",
];
const THEME_FILE: &str = "DllName";

#[derive(Debug, Default)]
pub(crate) struct Parts(pub(crate) Vec<u8>);

impl Parts {
    pub(crate) fn add(&mut self, bytes: &[u8]) {
        self.0.extend((bytes.len() as u64).to_le_bytes());
        self.0.extend(bytes);
    }
}

pub(crate) fn split_part(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (len, rest) = bytes.split_first_chunk()?;
    rest.split_at_checked(usize::try_from(u64::from_le_bytes(*len)).ok()?)
}

fn damaged() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn note_file(path: &Path, hasher: &mut impl Hasher) {
    let metadata = fs::metadata(path).ok();
    let known = metadata.map(|data| (data.len(), data.modified().ok()));
    (path, known).hash(hasher);
}

fn place(session: &Session) -> Option<PathBuf> {
    let user = session.person.get()?.to_text();
    let mut hasher = DefaultHasher::new();
    session.subsystem.as_ref()?.look().hash(&mut hasher);
    note_file(&std::env::current_exe().ok()?, &mut hasher);
    for library in LIBRARIES {
        note_file(&session.volume.place(library), &mut hasher);
    }
    for key in SETTINGS {
        let key = session
            .registry
            .open(None, &format!("\\REGISTRY\\USER\\{user}\\{key}"));
        for value in key.into_iter().flat_map(|key| key.values()) {
            if value.name.eq_ignore_ascii_case(THEME_FILE) {
                let file = crate::text::from_utf16_bytes_lossy(&value.data);
                let file = file.trim_end_matches('\0').to_lowercase();
                let inside = file.rsplit_once("\\resources\\").map(|(_, inside)| inside);
                let path = format!("Windows\\Resources\\{}", inside.unwrap_or(&file));
                note_file(&session.volume.place(&path), &mut hasher);
            }
            (value.name, value.kind, value.data).hash(&mut hasher);
        }
    }
    Some(
        session
            .cache
            .join("themes")
            .join(format!("{:016x}", hasher.finish())),
    )
}

pub(crate) fn store(session: &Session, folders: &[&str]) -> io::Result<()> {
    let (Some(place), Some(subsystem)) = (place(session), &session.subsystem) else {
        return Ok(());
    };
    let named = session.namespace.sections_in(folders);
    let (paths, mut sections): (Vec<_>, Vec<_>) = named.into_iter().unzip();
    let bitmaps = subsystem.shared_bitmaps(&mut sections);
    let mut head = Parts::default();
    head.0.extend(MAGIC);
    head.add(&(sections.len() as u64).to_le_bytes());
    let mut contents = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        let object = section.object();
        let section = object.expect::<Section>().map_err(|_| damaged())?;
        let SectionContents::Data { file, len } = section.contents() else {
            continue;
        };
        let len = len.load(std::sync::atomic::Ordering::Acquire);
        let path = paths.get(index).map(String::as_bytes);
        head.add(path.unwrap_or_default());
        head.add(
            &section
                .access()
                .map(Descriptor::to_bytes)
                .unwrap_or_default(),
        );
        head.add(&len.to_le_bytes());
        contents.push((file.as_fd().try_clone_to_owned()?, len));
    }
    head.add(&bitmaps);
    if let Some(folder) = place.parent() {
        fs::create_dir_all(folder)?;
        forget_others(folder);
    }
    let fresh = place.with_added_extension(std::process::id().to_string());
    let mut file = File::create(&fresh)?;
    let mut whole = Parts::default();
    whole.add(&head.0);
    file.write_all(&whole.0)?;
    for (from, len) in contents {
        let mut from = File::from(from);
        from.rewind()?;
        io::copy(&mut from.take(len), &mut file)?;
    }
    fs::rename(fresh, place)
}

fn forget_others(folder: &Path) {
    const KEPT: usize = 8;
    let mut themes: Vec<_> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.accessed().ok()?, entry.path())))
        .collect();
    themes.sort_unstable_by(|left, right| right.cmp(left));
    for (_, theme) in themes.iter().skip(KEPT) {
        let _ = fs::remove_file(theme);
    }
}

pub(crate) fn restore(session: &Session) -> io::Result<bool> {
    let (Some(place), Some(subsystem)) = (place(session), &session.subsystem) else {
        return Ok(false);
    };
    let mut file = match File::open(place) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let mut len = [0; 8];
    file.read_exact(&mut len)?;
    let mut head = Vec::new();
    let len = u64::from_le_bytes(len);
    (&mut file).take(len).read_to_end(&mut head)?;
    let rest = head.strip_prefix(&MAGIC).ok_or_else(damaged)?;
    let (count, mut rest) = split_part(rest).ok_or_else(damaged)?;
    let number = |bytes: &[u8]| Some(u64::from_le_bytes(bytes.try_into().ok()?));
    let mut sections = Vec::new();
    for _ in 0..number(count).ok_or_else(damaged)? {
        let mut next = || {
            let (part, after) = split_part(rest).ok_or_else(damaged)?;
            rest = after;
            Ok::<_, io::Error>(part)
        };
        let path = String::from_utf8_lossy(next()?).into_owned();
        let access = next()?;
        let access = (!access.is_empty()).then(|| Descriptor::from_bytes(access));
        let len = number(next()?).ok_or_else(damaged)?;
        let section = section_of(&mut file, len)?;
        let access = access.transpose().map_err(|_| damaged())?;
        let section = Object::Section(section.with_access(access));
        sections.push((path, ObjectRef::from_object(Arc::new(section))));
    }
    let (bitmaps, _) = split_part(rest).ok_or_else(damaged)?;
    let (paths, sections): (Vec<_>, Vec<_>) = sections.into_iter().unzip();
    if !subsystem.restore_shared_bitmaps(&sections, bitmaps) {
        return Ok(false);
    }
    for (path, section) in paths.iter().zip(sections) {
        if !path.is_empty() {
            let object = section.object().clone();
            session.namespace.add_permanent(path, object);
        }
    }
    Ok(true)
}

fn section_of(file: &mut File, len: u64) -> io::Result<Section> {
    let made = Section::anonymous(len).map_err(|_| damaged())?;
    if let SectionContents::Data { file: memory, .. } = made.contents() {
        let mut memory_file = File::from(memory.as_fd().try_clone_to_owned()?);
        if io::copy(&mut file.take(len), &mut memory_file)? != len {
            return Err(damaged());
        }
        memory.leave_copy()?;
    }
    Ok(made)
}
