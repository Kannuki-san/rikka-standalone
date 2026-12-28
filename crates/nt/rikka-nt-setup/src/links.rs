use std::path::{Component, Path, PathBuf};

const SYMBOLIC_LINK: u32 = 0xa000_000c;
const MOUNT_POINT: u32 = 0xa000_0003;
const DOS_NAMES: &str = "\\??\\";

pub(crate) fn is_link(tag: u32) -> bool {
    matches!(tag, SYMBOLIC_LINK | MOUNT_POINT)
}

fn text(data: &[u8], tag: u32) -> Option<(String, bool)> {
    const IS_RELATIVE: u8 = 1;
    let text_at = if tag == MOUNT_POINT { 8 } else { 12 };
    let number = |at: usize| {
        Some(usize::from(u16::from_le_bytes([
            *data.get(at)?,
            *data.get(at + 1)?,
        ])))
    };
    let start = text_at + number(0)?;
    let units = data.get(start..start + number(2)?)?.as_chunks::<2>().0;
    let units: Vec<u16> = units.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
    let is_relative = tag == SYMBOLIC_LINK && data.get(8)? & IS_RELATIVE != 0;
    Some((String::from_utf16(&units).ok()?, is_relative))
}

fn way(from: &Path, to: &Path) -> PathBuf {
    let shared = from
        .components()
        .zip(to.components())
        .take_while(|(from, to)| from == to)
        .count();
    let up = from.components().skip(shared).map(|_| Component::ParentDir);
    let way: PathBuf = up.chain(to.components().skip(shared)).collect();
    if way.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        way
    }
}

pub(crate) fn target(path: &Path, tag: u32, data: &[u8], is_directory: bool) -> Option<PathBuf> {
    let (text, is_relative) = text(data, tag)?;
    let target = if is_relative {
        PathBuf::from(text.replace('\\', "/"))
    } else {
        let text = text.strip_prefix(DOS_NAMES).unwrap_or(&text);
        let on_drive = text.get(3..).filter(|_| {
            text.as_bytes()[0].is_ascii_alphabetic() && text.as_bytes()[1..3] == *b":\\"
        })?;
        way(path.parent()?, Path::new(&on_drive.replace('\\', "/")))
    };
    let mut target = target.into_os_string();
    match (tag, is_directory) {
        (MOUNT_POINT, _) => target.push("/."),
        (_, true) => target.push("/"),
        (_, false) => {}
    }
    Some(target.into())
}
