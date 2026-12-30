use std::sync::Arc;

use rikka_clipboard_core::{
    COPIED_FILES, Offer, PNG, SECRET, SECRET_HINT, TEXT_TYPES, URI_LIST, dib as pictures, files_in,
    hdrop, html_format, offers_files, text_mime,
};
use rikka_nt_kernel::subsystem::{CodePage, User, host_path, windows_path};
use rikka_open::{path_to_uri, uri_to_path};

use super::{BITMAP, DIB, DIB_WITH_PROFILE, FIRST_NAMED, TEXT_ANSI, TEXT_OEM, TEXT_UNICODE};
use crate::gdi::{Format, GdiObject, Surface, dib, insert_surface};
use crate::session::Session;
use crate::text::read_letters;

const FILES: u32 = 15;
const DIB_HEADER_LEN: usize = 40;

const HTML: &str = "text/html";
const RICH: [&str; 2] = ["text/rtf", "application/rtf"];
const PHOTO: &str = "image/jpeg";
const CUT_FILES: &str = "application/x-kde-cutselection";
const FOREIGN_PREFIX: &str = "application/x-windows-format;name=";

const EFFECT_COPY: u32 = 1;
const EFFECT_MOVE: u32 = 2;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Names {
    html: u32,
    rich: u32,
    png: u32,
    photo: u32,
    effect: u32,
    secret: u32,
}

impl Names {
    pub(crate) fn of(session: &Session) -> Self {
        let mut windows = session.windows.lock();
        let mut add = |name| u32::from(windows.atoms.add(name));
        Self {
            html: add("HTML Format"),
            rich: add("Rich Text Format"),
            png: add("PNG"),
            photo: add("JFIF"),
            effect: add("Preferred DropEffect"),
            secret: add("ExcludeClipboardContentFromMonitorProcessing"),
        }
    }
}

pub(crate) struct Given<'a> {
    pub(crate) formats: &'a [u32],
    pub(crate) read: &'a dyn Fn(u32) -> Option<Arc<Vec<u8>>>,
}

impl Given<'_> {
    fn first_of(&self, formats: &[u32]) -> Option<u32> {
        let mut formats = formats.iter().copied();
        formats.find(|format| self.formats.contains(format))
    }

    pub(crate) fn types(&self, session: &Session, names: Names) -> Vec<String> {
        let has = |formats: &[u32]| self.first_of(formats).is_some();
        let mut types: Vec<&str> = Vec::new();
        if has(&[TEXT_UNICODE, TEXT_ANSI, TEXT_OEM]) {
            types.extend(TEXT_TYPES);
        }
        if has(&[names.html]) {
            types.push(HTML);
        }
        if has(&[names.rich]) {
            types.extend(RICH);
        }
        if has(&[names.png, DIB_WITH_PROFILE, DIB, BITMAP]) {
            types.push(PNG);
        }
        if has(&[names.photo]) {
            types.push(PHOTO);
        }
        if has(&[FILES]) {
            types.extend([URI_LIST, COPIED_FILES, CUT_FILES]);
        }
        if has(&[names.secret]) {
            types.push(SECRET_HINT);
        }
        let mut types: Vec<String> = types.into_iter().map(str::to_owned).collect();
        let own = [
            names.html,
            names.rich,
            names.png,
            names.photo,
            names.effect,
            names.secret,
        ];
        let windows = session.windows.lock();
        let foreign = self
            .formats
            .iter()
            .filter(|format| **format >= FIRST_NAMED && !own.contains(format));
        types.extend(foreign.map(|format| {
            let name = windows.atoms.text(*format as u16);
            format!("{FOREIGN_PREFIX}{name}")
        }));
        types
    }

    pub(crate) fn source_of(&self, session: &Session, names: Names, mime: &str) -> Option<u32> {
        if let Some(name) = mime.strip_prefix(FOREIGN_PREFIX) {
            let format = session.windows.lock().atoms.find(name)?;
            return self.first_of(&[format.into()]);
        }
        match mime {
            HTML => self.first_of(&[names.html]),
            PNG => self.first_of(&[names.png, DIB_WITH_PROFILE, DIB, BITMAP]),
            PHOTO => self.first_of(&[names.photo]),
            URI_LIST | COPIED_FILES | CUT_FILES => self.first_of(&[FILES]),
            SECRET_HINT => self.first_of(&[names.secret]),
            mime if RICH.contains(&mime) => self.first_of(&[names.rich]),
            mime if TEXT_TYPES.contains(&mime) => {
                self.first_of(&[TEXT_UNICODE, TEXT_ANSI, TEXT_OEM])
            }
            _ => None,
        }
    }

    pub(crate) fn render(
        &self,
        session: &Session,
        names: Names,
        mime: &str,
        letters: CodePage<'_>,
    ) -> Option<Vec<u8>> {
        let source = self.source_of(session, names, mime)?;
        if mime == SECRET_HINT {
            return Some(SECRET.as_bytes().to_vec());
        }
        let bytes = (self.read)(source)?;
        match source {
            TEXT_UNICODE | TEXT_ANSI | TEXT_OEM => {
                Some(text_from(source, letters, &bytes).into_bytes())
            }
            DIB | DIB_WITH_PROFILE | BITMAP => png_from_dib(&bytes),
            FILES => {
                let paths = hdrop::to_paths(&bytes);
                let uris: Vec<_> = paths
                    .iter()
                    .map(|path| path_to_uri(&host_path(path)))
                    .collect();
                let files = Offer::files(&uris, self.moves_files(names));
                files.data(mime).map(|bytes| bytes.to_vec())
            }
            format if format == names.html => html_format::decode(&bytes).map(String::into_bytes),
            _ => Some(bytes.to_vec()),
        }
    }

    fn moves_files(&self, names: Names) -> bool {
        let effect = self
            .first_of(&[names.effect])
            .and_then(|effect| (self.read)(effect));
        let effect = effect.and_then(|bytes| bytes.first_chunk().copied());
        effect.is_some_and(|bytes| {
            let effect = u32::from_le_bytes(bytes);
            effect & EFFECT_MOVE != 0 && effect & EFFECT_COPY == 0
        })
    }
}

pub(crate) fn formats_of(
    session: &Session,
    names: Names,
    offered: &[String],
) -> Vec<(u32, String)> {
    let mut formats = Vec::new();
    let mut add = |format: u32, mime: &str| formats.push((format, mime.to_owned()));
    let has = |mime: &str| offered.iter().any(|known| known == mime);
    if offers_files(offered) {
        let mime = if has(COPIED_FILES) {
            COPIED_FILES
        } else {
            URI_LIST
        };
        add(FILES, mime);
        add(names.effect, mime);
    }
    if let Some(mime) = text_mime(offered) {
        add(TEXT_UNICODE, mime);
    }
    if has(HTML) {
        add(names.html, HTML);
    }
    if let Some(mime) = RICH.into_iter().find(|mime| has(mime)) {
        add(names.rich, mime);
    }
    if has(PNG) {
        for format in [names.png, DIB, DIB_WITH_PROFILE] {
            add(format, PNG);
        }
    }
    if has(PHOTO) {
        add(names.photo, PHOTO);
    }
    if has(SECRET_HINT) {
        add(names.secret, SECRET_HINT);
    }
    for mime in offered {
        if let Some(name) = mime.strip_prefix(FOREIGN_PREFIX) {
            add(session.windows.lock().atoms.add(name).into(), mime);
        }
    }
    formats
}

pub(crate) fn to_format(
    names: Names,
    format: u32,
    mime: &str,
    read: impl Fn(&str) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let files = || files_in(&[mime.to_owned()], &read);
    match format {
        FILES => {
            let uris = files()?.uris;
            let paths = uris.iter().filter_map(|uri| uri_to_path(uri));
            hdrop::from_paths(&paths.map(|path| windows_path(&path)).collect::<Vec<_>>())
        }
        format if format == names.effect => {
            let effect = if files()?.cut {
                EFFECT_MOVE
            } else {
                EFFECT_COPY
            };
            Some(effect.to_le_bytes().to_vec())
        }
        TEXT_UNICODE => Some(to_wide_lines(&String::from_utf8_lossy(&read(mime)?))),
        DIB => dib_from_png(&read(mime)?, |picture| {
            let picture = &picture;
            let row = picture.width as usize * 4;
            Some(dib_bytes(
                picture.width as i32,
                picture.height as i32,
                |x, y| {
                    let at = y as usize * row + x as usize * 4;
                    let [red, green, blue, alpha] =
                        [0, 1, 2, 3].map(|part| picture.pixels[at + part]);
                    u32::from_le_bytes([blue, green, red, alpha])
                },
            ))
        }),
        DIB_WITH_PROFILE => dib_from_png(&read(mime)?, |picture| pictures::encode_v5(&picture)),
        format if format == names.html => {
            Some(html_format::encode(&String::from_utf8_lossy(&read(mime)?)))
        }
        _ => read(mime),
    }
}

pub(super) fn terminated_text(letters: CodePage<'_>, bytes: &[u8]) -> String {
    let end = bytes.iter().position(|byte| *byte == 0);
    read_letters(letters, &bytes[..end.unwrap_or(bytes.len())])
}

fn text_from(format: u32, letters: CodePage<'_>, bytes: &[u8]) -> String {
    let text = if format == TEXT_UNICODE {
        let units = bytes
            .as_chunks()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit));
        let units = units.take_while(|unit| *unit != 0).collect::<Vec<_>>();
        String::from_utf16_lossy(&units)
    } else {
        terminated_text(letters, bytes)
    };
    text.replace("\r\n", "\n")
}

fn to_wide_lines(text: &str) -> Vec<u8> {
    text.replace("\r\n", "\n")
        .replace('\n', "\r\n")
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn picture_of_dib(bytes: &[u8]) -> Option<Surface> {
    let start = bytes.as_ptr() as u64;
    let described = dib::Description::read(User::new(start), 0, &[]).ok()?;
    let end = described.bits_offset() as usize + described.bits_len();
    if end > bytes.len() {
        return None;
    }
    described.picture_at(start + described.bits_offset()).ok()
}

fn copied(from: &Surface) -> Option<Surface> {
    let mut copy = Surface::new(from.width, from.height, Format::Rgb32, false);
    for y in 0..from.height {
        for x in 0..from.width {
            copy.write(x, y, from.read(x, y));
        }
    }
    Some(copy)
}

pub(super) fn bitmap_from_dib(bytes: &[u8]) -> Option<u32> {
    let handle = insert_surface(copied(&picture_of_dib(bytes)?)?, false);
    (handle != 0).then_some(handle)
}

fn dib_bytes(width: i32, height: i32, read: impl Fn(i32, i32) -> u32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(DIB_HEADER_LEN + (width * height * 4) as usize);
    for word in [DIB_HEADER_LEN as u32, width as u32, height as u32] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([1, 0, 32, 0]);
    bytes.extend([0; 4]);
    bytes.extend((width as u32 * height as u32 * 4).to_le_bytes());
    bytes.resize(DIB_HEADER_LEN, 0);
    for y in (0..height).rev() {
        for x in 0..width {
            bytes.extend(read(x, y).to_le_bytes());
        }
    }
    bytes
}

pub(crate) fn dib_from_bitmap(session: &Session, bitmap: u32) -> Option<Vec<u8>> {
    let Some(GdiObject::Bitmap(bitmap)) = session.gdi.get(bitmap) else {
        return None;
    };
    let surface = bitmap.surface.lock();
    Some(dib_bytes(surface.width, surface.height, |x, y| {
        surface.read(x, y)
    }))
}

fn dib_from_png(
    bytes: &[u8],
    write: impl Fn(pictures::Rgba) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let limits = rikka_png::Limits {
        max_width: 0x8000,
        max_height: 0x8000,
        max_bytes: 1 << 30,
    };
    let mut samples = Vec::new();
    let (width, height) = rikka_png::Decoder::new()
        .rgba8(bytes, &limits, &mut samples)
        .inspect_err(|error| tracing::warn!("failed to read picture of clipboard: {error}"))
        .ok()?;
    write(pictures::Rgba {
        width,
        height,
        pixels: samples,
    })
}

fn png_from_dib(bytes: &[u8]) -> Option<Vec<u8>> {
    let has_alpha = |picture: &pictures::Rgba| {
        picture
            .pixels
            .iter()
            .skip(3)
            .step_by(4)
            .any(|alpha| *alpha != 0)
    };
    match pictures::decode(bytes).filter(has_alpha) {
        Some(picture) => png(
            picture.width,
            picture.height,
            rikka_png::Layout::Rgba8,
            &picture.pixels,
        ),
        None => {
            let picture = picture_of_dib(bytes)?;
            let mut samples = Vec::with_capacity((picture.width * picture.height * 3) as usize);
            for y in 0..picture.height {
                for x in 0..picture.width {
                    let [blue, green, red, _] = picture.read(x, y).to_le_bytes();
                    samples.extend([red, green, blue]);
                }
            }
            let (width, height) = (picture.width as u32, picture.height as u32);
            png(width, height, rikka_png::Layout::Rgb8, &samples)
        }
    }
}

fn png(width: u32, height: u32, layout: rikka_png::Layout, bytes: &[u8]) -> Option<Vec<u8>> {
    let mut png = Vec::new();
    rikka_png::Encoder::new(rikka_png::Level::Fast)
        .encode(
            rikka_png::Pixels {
                width,
                height,
                layout,
                bytes,
            },
            &rikka_png::Metadata::default(),
            &mut png,
        )
        .inspect_err(|error| tracing::warn!("failed to write picture of clipboard: {error}"))
        .ok()?;
    Some(png)
}
