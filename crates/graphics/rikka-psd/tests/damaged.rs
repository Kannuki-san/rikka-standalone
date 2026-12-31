use rikka_psd::{
    ColorMode, Depth, Document, ResourceData, Thumbnail, ThumbnailFormat, Version, resource_id,
};
use rikka_test_property::Property;

use crate::round_trip::rich_document;

const LARGEST_CANVAS: u64 = 1 << 20;

fn exercise(document: &Document) {
    let _ = document.to_bytes();
    if u64::from(document.width) * u64::from(document.height) > LARGEST_CANVAS {
        return;
    }
    let _ = document.composite_rgba8();
    for layer in document.layer_records() {
        let _ = layer.effects();
        if layer.bounds.area() <= LARGEST_CANVAS {
            let _ = document.layer_rgba(layer);
        }
        let _ = document.layer_mask_plane(layer);
    }
    for pattern in document.patterns() {
        let _ = pattern.pixels();
    }
}

#[test]
fn thumbnails_of_absurd_size_have_no_pixels() {
    for (width, height) in [(0, 0), (0, 40), (u32::MAX, u32::MAX)] {
        let mut document = Document::new(4, 4, Depth::Eight, ColorMode::Rgb);
        let thumbnail = Thumbnail {
            format: ThumbnailFormat::Raw,
            width,
            height,
            data: vec![0; 64],
        };
        let resources = &mut document.resources;
        resources.set(resource_id::THUMBNAIL, ResourceData::Thumbnail(thumbnail));
        let read = Document::read(&document.to_bytes().unwrap()).unwrap();
        let read = read.resources.thumbnail().unwrap();
        assert_eq!((read.width, read.height), (width, height));
        assert_eq!(read.raw_rgb8(), None);
    }
}

#[test]
fn damaged_documents_never_panic() {
    let originals: Vec<Vec<u8>> = [
        (Version::Psd, Depth::Eight),
        (Version::Psd, Depth::Sixteen),
        (Version::Psb, Depth::ThirtyTwo),
    ]
    .into_iter()
    .map(|(version, depth)| rich_document(version, depth).to_bytes().unwrap())
    .collect();
    Property::new().cases(1024).check(
        |source| {
            let original = source.below(originals.len());
            source.damage(&originals[original])
        },
        |damaged| {
            if let Ok(document) = Document::read(&damaged.0) {
                exercise(&document);
            }
        },
    );
}
