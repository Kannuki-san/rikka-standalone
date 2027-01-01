use std::path::PathBuf;

use rikka_format::{name_stem, safe_file_name};
use rikka_image::Format;
use rikka_open::uri_to_path;
use rikka_ui::{Accept, DragOffer, URI_LIST};

const CONTENTS: &str = "application/octet-stream";
const PICTURES: &str = "image/";
const SVG: &str = "svg";
const SVG_TYPE: &str = "image/svg+xml";

#[must_use]
pub fn accepts(offer: &DragOffer) -> Option<Accept> {
    if offer.is_ours() {
        return None;
    }
    if offer.has_uris() {
        return Some(Accept::copy(URI_LIST));
    }
    PictureType::offered(offer).map(|picture| Accept::copy(picture.mime))
}

pub(crate) fn files(offer: &DragOffer) -> Vec<PathBuf> {
    offer
        .uris()
        .iter()
        .filter_map(|uri| uri_to_path(uri))
        .collect()
}

pub(crate) struct Picture {
    pub(crate) name: String,
    pub(crate) bytes: Vec<u8>,
}

impl Picture {
    pub(crate) fn read(offer: &DragOffer, unnamed: &str) -> Option<Picture> {
        let offered = PictureType::offered(offer)?;
        let bytes = offer.read(&offered.mime)?;
        let extension = offered.extension(&bytes)?;
        let name = offered.name.as_deref().and_then(safe_file_name);
        let stem = name.as_deref().map_or(unnamed, name_stem);
        Some(Picture {
            name: format!("{stem}.{extension}"),
            bytes,
        })
    }
}

struct PictureType {
    mime: String,
    name: Option<String>,
}

impl PictureType {
    fn offered(offer: &DragOffer) -> Option<PictureType> {
        let mimes = offer.mimes();
        mimes
            .iter()
            .find_map(|mime| PictureType::contents(mime))
            .or_else(|| mimes.iter().find_map(|mime| PictureType::plain(mime)))
    }

    fn contents(mime: &str) -> Option<PictureType> {
        let name = named_contents(mime)?;
        extension_of(&name)
            .is_some_and(is_picture_extension)
            .then(|| PictureType {
                mime: mime.to_owned(),
                name: Some(name),
            })
    }

    fn plain(mime: &str) -> Option<PictureType> {
        let known = mime.starts_with(PICTURES)
            && (mime == SVG_TYPE || Format::from_mime_type(mime).is_some());
        known.then(|| PictureType {
            mime: mime.to_owned(),
            name: None,
        })
    }

    fn extension(&self, bytes: &[u8]) -> Option<String> {
        let named = self.name.as_deref().and_then(extension_of);
        match Format::detect(bytes) {
            Some(format) => Some(
                named
                    .filter(|named| Format::from_extension(named) == Some(format))
                    .unwrap_or(format.extension())
                    .to_owned(),
            ),
            None => {
                let drawn = self.mime == SVG_TYPE
                    || named.is_some_and(|named| named.eq_ignore_ascii_case(SVG));
                (drawn && !bytes.is_empty()).then(|| SVG.to_owned())
            }
        }
    }
}

fn is_picture_extension(extension: &str) -> bool {
    extension.eq_ignore_ascii_case(SVG) || Format::from_extension(extension).is_some()
}

fn extension_of(name: &str) -> Option<&str> {
    name.rsplit_once('.').map(|(_, extension)| extension)
}

fn named_contents(mime: &str) -> Option<String> {
    let value = mime
        .strip_prefix(CONTENTS)?
        .trim_start_matches([';', ' '])
        .strip_prefix("name=")?;
    let Some(quoted) = value.strip_prefix('"') else {
        return Some(value.to_owned());
    };
    let mut name = String::with_capacity(quoted.len());
    let mut characters = quoted.chars();
    while let Some(character) = characters.next() {
        match character {
            '"' => break,
            '\\' => name.extend(characters.next()),
            plain => name.push(plain),
        }
    }
    Some(name)
}
