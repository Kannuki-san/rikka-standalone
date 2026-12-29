//! Still pictures as video material: plain image files and layered PSDs alike.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use rikka_image::Image;
use rikka_media_format::Kind;
use rikka_psd::FileHeader;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Unreadable(#[from] std::io::Error),
    #[error(transparent)]
    Picture(#[from] rikka_image::Error),
    #[error(transparent)]
    Header(#[from] rikka_psd::Error),
    #[error(transparent)]
    Layers(#[from] rikka_psd_flatten::Error),
}

/// Whether the name of a file is that of a picture with layers.
#[must_use]
pub fn is_layered(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("psd") || extension.eq_ignore_ascii_case("psb")
    })
}

/// Whether the name of a file is that of a still picture.
#[must_use]
pub fn is_still(path: &Path) -> bool {
    is_layered(path) || rikka_media_format::kind(path) == Some(Kind::Picture)
}

/// Reads only as much of the file as tells its size.
pub fn dimensions(path: &Path) -> Result<(u32, u32)> {
    if !is_layered(path) {
        return Ok(rikka_image::read(path).probe()?.dimensions());
    }
    let mut bytes = Vec::with_capacity(FileHeader::LEN);
    File::open(path)?
        .take(FileHeader::LEN as u64)
        .read_to_end(&mut bytes)?;
    let header = FileHeader::read(&bytes)?;
    Ok((header.width, header.height))
}

/// Reads the whole picture, the layers of a PSD put together, with what is clear left clear.
pub fn read(path: &Path) -> Result<Image> {
    if !is_layered(path) {
        return Ok(rikka_image::read(path).decode()?);
    }
    let flat = rikka_psd_flatten::flatten(path)?;
    Ok(Image::from_rgba8(
        flat.width,
        flat.height,
        flat.pixels.to_vec(),
    )?)
}
