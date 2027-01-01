use std::fs::Metadata;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use rikka_format::display_file_name;
use rikka_mime::{Database, Family};
use rikka_open::path_to_uri;
use rikka_thumbnails::{Cache, Size as Stored};
use rikka_types::Size;
use rikka_ui::{ImageSource, hash_of};

const LONGEST_SIDE: u32 = 256;

const THUMBNAILS: [Stored; 3] = [Stored::Large, Stored::Normal, Stored::XLarge];

static TYPES: LazyLock<Database> = LazyLock::new(Database::load);

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    path: Arc<Path>,
    family: Family,
    preview: Option<Preview>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    path: Arc<Path>,
    stamp: u64,
    pixels: Size,
}

impl Item {
    pub(crate) fn read(path: &Path) -> Option<Item> {
        let metadata = std::fs::metadata(path).ok()?;
        let family = match metadata.is_dir() {
            true => Family::Folder,
            false => Family::from_mime(&TYPES.for_file(path)),
        };
        let path = Arc::from(path);
        Some(Item {
            preview: preview(&path, &metadata, family),
            path,
            family,
        })
    }

    #[must_use]
    pub fn path(&self) -> &Arc<Path> {
        &self.path
    }

    #[must_use]
    pub fn uri(&self) -> String {
        path_to_uri(&self.path)
    }

    #[must_use]
    pub fn name(&self) -> String {
        display_file_name(&self.path)
    }

    #[must_use]
    pub fn family(&self) -> Family {
        self.family
    }

    #[must_use]
    pub fn preview(&self) -> Option<&Preview> {
        self.preview.as_ref()
    }
}

impl Preview {
    #[must_use]
    pub fn source(&self) -> ImageSource {
        ImageSource::file_at(Arc::clone(&self.path), self.stamp).no_larger_than(LONGEST_SIDE)
    }

    #[must_use]
    pub fn pixels(&self) -> Size {
        self.pixels
    }
}

fn preview(path: &Arc<Path>, metadata: &Metadata, family: Family) -> Option<Preview> {
    if family == Family::Folder {
        return None;
    }
    let (path, pixels) = thumbnail(path, metadata).or_else(|| match family {
        Family::Image => {
            let info = rikka_image::read(&**path).probe().ok()?;
            Some((Arc::clone(path), info.size()))
        }
        _ => None,
    })?;
    let stamp = hash_of((metadata.modified().ok(), metadata.len(), metadata.ino()));
    Some(Preview {
        path,
        stamp,
        pixels,
    })
}

fn thumbnail(path: &Path, metadata: &Metadata) -> Option<(Arc<Path>, Size)> {
    let cache = Cache::shared()?;
    let uri = path_to_uri(path);
    let modified = metadata.modified().ok()?;
    THUMBNAILS.into_iter().find_map(|size| {
        let thumbnail = cache.path_of(&uri, size);
        let pixels = Cache::describing(&thumbnail, &uri, modified)?;
        Some((Arc::from(thumbnail), pixels))
    })
}
