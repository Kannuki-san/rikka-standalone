use std::collections::HashSet;

use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::{User, host_path, set_last_error};

use super::font::{LoadedFace, LogFont, Source, fonts};
use super::gdi;
use super::typography::{TextMetrics, metrics_of};

const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const DEFAULT_CHARSET: u32 = 1;

const FULL_NAME_LEN: usize = 64;
const STYLE_LEN: usize = 32;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct ListedFont {
    font: LogFont,
    full_name: [u16; FULL_NAME_LEN],
    style: [u16; STYLE_LEN],
    script: [u16; STYLE_LEN],
    axes: [u32; 18],
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct ListedMetrics {
    metrics: TextMetrics,
    flags: u32,
    design_units: u32,
    cell_height: u32,
    average_width: u32,
    coverage: [u32; 6],
    axes: [u32; 162],
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Record {
    len: u32,
    metrics_at: u32,
    kind: u32,
    font: ListedFont,
    metrics: ListedMetrics,
}

unsafe impl Plain for Record {}

fn units<const LEN: usize>(text: &str) -> [u16; LEN] {
    let mut units = [0; LEN];
    for (slot, unit) in units[..LEN - 1].iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
    }
    units
}

fn script_name(charset: u8) -> &'static str {
    match charset {
        0 => "欧文",
        2 => "シンボル",
        128 => "日本語",
        129 => "ハングル",
        134 => "中国語 (簡体字)",
        136 => "中国語 (繁体字)",
        161 => "ギリシャ語",
        162 => "トルコ語",
        163 => "ベトナム語",
        177 => "ヘブライ語",
        178 => "アラビア語",
        186 => "バルト諸国言語",
        204 => "キリル言語",
        222 => "タイ語",
        238 => "中央ヨーロッパ言語",
        _ => "",
    }
}

fn describe(face: &LoadedFace, family: &str, charset: u8) -> Record {
    const TRUETYPE: u32 = 4;
    const SIGNATURE: u32 = 0x0800_7664;
    const IS_ITALIC: u32 = 1 << 0;
    const IS_BOLD: u32 = 1 << 5;
    const IS_REGULAR: u32 = 1 << 6;
    let mut wanted = LogFont::new(0, family);
    wanted.weight = face.weight.into();
    wanted.is_italic = face.is_italic.into();
    wanted.charset = charset;
    let font = fonts().at_design_size(face, wanted);
    let metrics = metrics_of(&font);
    wanted.height = metrics.height;
    wanted.width = metrics.average_width;
    wanted.pitch_and_family = metrics.pitch_and_family;
    let mut flags = 0;
    for (is_set, flag) in [
        (face.is_italic, IS_ITALIC),
        (face.is_bold, IS_BOLD),
        (!face.is_italic && !face.is_bold, IS_REGULAR),
    ] {
        if is_set {
            flags |= flag;
        }
    }
    let [full_name, style] = &face.names;
    let mut axes = [0; 18];
    axes[0] = SIGNATURE;
    Record {
        len: size_of::<Record>() as u32,
        metrics_at: (size_of::<u32>() + size_of::<ListedFont>()) as u32,
        kind: TRUETYPE,
        font: ListedFont {
            font: wanted,
            full_name: units(full_name),
            style: units(style),
            script: units(script_name(charset)),
            axes,
        },
        metrics: ListedMetrics {
            metrics,
            flags,
            design_units: font.units_per_em() as u32,
            cell_height: metrics.height as u32,
            average_width: metrics.average_width as u32,
            coverage: face.coverage,
            axes: [0; 162],
        },
    }
}

fn listed(family: Option<&str>, charset: u32, by_charset: bool) -> Vec<Record> {
    let faces = fonts().listed();
    let real = family.map(|family| {
        let known = fonts()
            .substitutes()
            .find(|(name, _)| name.eq_ignore_ascii_case(family));
        known.map_or(family, |(_, real)| real.as_str())
    });
    let mut seen: HashSet<(String, String, u8)> = HashSet::new();
    let mut records = Vec::new();
    let mut ordered: Vec<_> = faces.iter().collect();
    ordered.sort_by_key(|face| (face.is_bold, face.is_italic));
    for face in ordered {
        if real.is_some_and(|real| !face.is_named(real)) {
            continue;
        }
        let name = family.unwrap_or(face.family());
        for own in face.charsets() {
            if charset != DEFAULT_CHARSET && charset != u32::from(own) {
                continue;
            }
            let style = match family {
                Some(_) => face.names[1].clone(),
                None => String::new(),
            };
            let key = (face.family().to_owned(), style, own);
            if seen.insert(key) {
                records.push(describe(face, name, own));
            }
            if !by_charset {
                break;
            }
        }
    }
    records
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn list(
    _dc: u32,
    kind: u32,
    _flags: u32,
    name_len: u32,
    name: User<u16>,
    charset: u32,
    len: User<u32>,
    to: User<u8>,
) -> bool {
    const BY_CHARSET: u32 = 3;
    let family = match name.given().map(|name| name.read_all(name_len as usize)) {
        Some(Ok(units)) => Some(String::from_utf16_lossy(&units)),
        Some(Err(_)) => return false,
        None => None,
    };
    let family = family
        .as_deref()
        .map(|family| family.trim_end_matches('\0'))
        .filter(|family| !family.is_empty());
    let Ok(room) = len.read() else {
        return false;
    };
    let records = listed(family, charset, kind == BY_CHARSET);
    let needed = size_of_val(records.as_slice()) as u32;
    if len.write(needed).is_err() {
        return false;
    }
    if to.is_null() {
        return true;
    }
    if room < needed {
        set_last_error(ERROR_INSUFFICIENT_BUFFER);
        return false;
    }
    to.cast().write_all(&records).is_ok()
}

const IS_PRIVATE: u32 = 0x10;
const IS_NOT_LISTED: u32 = 0x20;

fn files(names: User<u16>, len: u32) -> Vec<String> {
    let units = names.read_all(len as usize).unwrap_or_default();
    String::from_utf16_lossy(&units)
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(crate) fn add_files(
    names: User<u16>,
    len: u32,
    _count: u32,
    flags: u32,
    _thread: u32,
    _axes: u64,
) -> u32 {
    let is_listed = flags & (IS_PRIVATE | IS_NOT_LISTED) == 0 || flags & IS_NOT_LISTED == 0;
    files(names, len)
        .iter()
        .map(|name| fonts().add_file(host_path(name), is_listed))
        .sum()
}

pub(crate) fn remove_files(
    names: User<u16>,
    len: u32,
    _count: u32,
    _flags: u32,
    _thread: u32,
    _axes: u64,
) -> bool {
    files(names, len)
        .iter()
        .all(|name| fonts().remove(&Source::File(host_path(name))))
}

pub(crate) fn add_memory(
    data: User<u8>,
    len: u32,
    _axes: u64,
    _axes_len: u32,
    count: User<u32>,
) -> u32 {
    let (Some(gdi), Ok(data)) = (gdi(), data.read_all(len as usize)) else {
        return 0;
    };
    let handle = gdi.insert_marker();
    let added = fonts().add_memory(data, handle);
    if added == 0 || count.write(added).is_err() {
        gdi.remove(handle);
        return 0;
    }
    handle
}

pub(crate) fn remove_memory(handle: u32) -> bool {
    fonts().remove(&Source::Memory(handle)) && gdi().is_some_and(|gdi| gdi.remove(handle))
}
