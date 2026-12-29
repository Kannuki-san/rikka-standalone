use rikka_psd::BlendMode;
use rikka_psd_render::{refresh_composite, render_rgba};

use crate::support::*;
use rikka_image_edit::Reposition;
use rikka_paint_document::{Action, Area, Error, Layer, PixelChange, PlacedImage, Region, Saving};

fn layer_named(document: &Document, name: &str) -> LayerId {
    fn find(layers: &[Layer], name: &str) -> Option<LayerId> {
        layers.iter().find_map(|layer| match layer.name == name {
            true => Some(layer.id),
            false => find(&layer.children, name),
        })
    }
    find(&document.layers(), name).unwrap_or_else(|| panic!("no layer named {name}"))
}

fn refused(document: &mut Document, edit: Edit) -> Error {
    document.apply(&edit).expect_err("a refused edit")
}

fn stack(layers: Vec<(&str, [u8; 4], BlendMode, u8)>) -> rikka_psd::Document {
    let mut document = rikka_psd::Document::new(2, 2, PsdDepth::Eight, ColorMode::Rgb);
    for (name, color, blend, opacity) in layers {
        let mut record = rikka_psd::Layer::new(name);
        document
            .set_layer_rgba(&mut record, 0, 0, &filled(2, 2, color), Compression::Rle)
            .expect("a layer");
        record.blend_mode = blend;
        record.opacity = opacity;
        document.layers.push(Node::Layer(record));
    }
    document
}

fn opened_stack(name: &str, document: &rikka_psd::Document) -> Document {
    let mut stored = document.clone();
    refresh_composite(&mut stored).expect("a composite");
    let path = write_fixture(name, &stored.to_bytes().expect("a document"));
    Document::open(&path, &imaging()).expect("an open document")
}

fn rendered(document: &rikka_psd::Document) -> Vec<u8> {
    render_rgba(document).expect("a render").to_rgba8()
}

fn close(left: &[u8], right: &[u8]) {
    assert_eq!(left.len(), right.len());
    for (a, b) in left.iter().zip(right) {
        assert!(a.abs_diff(*b) <= 1, "{left:?} differs from {right:?}");
    }
}

#[test]
fn opacity_and_blend_match_psd_render() {
    let source = stack(vec![
        ("paper", BLUE, BlendMode::Normal, 255),
        ("ink", RED, BlendMode::Normal, 255),
    ]);
    let mut document = opened_stack("restyle.psd", &source);
    let ink = layer_named(&document, "ink");

    edit(
        &mut document,
        Edit::SetOpacity {
            layer: ink,
            opacity: 0.5,
        },
    );
    edit(
        &mut document,
        Edit::SetBlend {
            layer: ink,
            blend: BlendMode::Screen,
        },
    );
    let renamed = edit(
        &mut document,
        Edit::RenameLayer {
            layer: ink,
            name: String::from("glow"),
        },
    );

    assert_eq!(renamed.pixels, PixelChange::Unchanged);
    assert!(renamed.layers);
    let expected = stack(vec![
        ("paper", BLUE, BlendMode::Normal, 255),
        ("glow", RED, BlendMode::Screen, 128),
    ]);
    close(&whole_pixels(&document), &rendered(&expected));
    assert_eq!(
        &document.history().actions()[1..],
        [
            Action::LayerOpacity,
            Action::LayerBlend,
            Action::RenameLayer
        ]
    );
    assert!(matches!(
        refused(
            &mut document,
            Edit::SetBlend {
                layer: ink,
                blend: BlendMode::PassThrough,
            },
        ),
        Error::PassThroughOutsideGroup
    ));
    edit(&mut document, Edit::Undo);
    edit(&mut document, Edit::Undo);
    edit(&mut document, Edit::Undo);
    assert_eq!(first_pixel(&document), RED);
}

#[test]
fn a_placed_image_becomes_a_layer_that_transforms() {
    let red = Image::from_rgba8(2, 2, RED.repeat(4))
        .expect("an image")
        .write(rikka_image::Png)
        .to_bytes()
        .expect("a png");
    let path = write_fixture("placed.png", &red);
    let mut document = opened_picture("under.png", 8, &[WHITE; 64]);
    let pixel = |document: &Document, x: usize, y: usize| {
        whole_pixels(document)[(y * 8 + x) * 4..][..4].to_vec()
    };

    let paper = document.layers()[0].id;
    let placed = document
        .apply(&Edit::PlaceImage {
            above: paper,
            image: PlacedImage::new(path, "Red"),
        })
        .expect("a placed image");
    let layer = placed.layer.expect("the new layer is chosen");
    assert_eq!(layer_named(&document, "Red"), layer);
    assert_eq!(document.history().actions().len(), 2);
    assert_eq!(pixel(&document, 3, 3), RED);
    assert_eq!(pixel(&document, 5, 5), WHITE);
    let extent = |document: &mut Document| document.layer_extent(layer).expect("an extent");
    assert_eq!(extent(&mut document), Some(Area::new(3, 3, 2, 2)));

    let moved = Recipe::new().then(Reposition::new([
        [1.0, 0.0, 3.0],
        [0.0, 1.0, -3.0],
        [0.0, 0.0, 1.0],
    ]));
    document
        .apply(&Edit::Develop {
            layer,
            recipe: moved.clone(),
        })
        .expect("a moved layer");
    assert_eq!(extent(&mut document), Some(Area::new(6, 0, 2, 2)));
    assert_eq!(pixel(&document, 3, 3), WHITE);
    assert!(matches!(
        refused(
            &mut document,
            Edit::Develop {
                layer: paper,
                recipe: moved,
            }
        ),
        Error::BackgroundLocked
    ));

    document.apply(&Edit::Undo).expect("undo");
    document.apply(&Edit::Undo).expect("undo");
    assert_eq!(document.layers().len(), 1);
}

fn parts() -> Document {
    opened_stack(
        "parts.psd",
        &stack(vec![
            ("paper", WHITE, BlendMode::Normal, 255),
            ("face", RED, BlendMode::Normal, 128),
            ("shade", BLUE, BlendMode::Multiply, 200),
            ("line", BLUE, BlendMode::Normal, 90),
        ]),
    )
}

fn pixels(document: &Document) -> Vec<u8> {
    let picture = document.composite().expect("a composite");
    picture.to_rgba8().expect("its pixels")
}

#[test]
fn grouping_and_ungrouping_keep_the_picture() {
    let mut document = parts();
    let before = pixels(&document);
    let group = Edit::GroupLayers {
        layers: vec![
            layer_named(&document, "shade"),
            layer_named(&document, "face"),
        ],
        name: "head".to_owned(),
    };
    edit(&mut document, group);

    let layers = document.layers();
    let names: Vec<&str> = layers.iter().map(|layer| layer.name.as_str()).collect();
    assert_eq!(names, ["line", "head", "paper"]);
    let inside: Vec<&str> = layers[1]
        .children
        .iter()
        .map(|layer| layer.name.as_str())
        .collect();
    assert_eq!(inside, ["shade", "face"]);
    assert_eq!(pixels(&document), before);

    let ungroup = Edit::Ungroup {
        layer: layer_named(&document, "head"),
    };
    edit(&mut document, ungroup);
    let layers = document.layers();
    let names: Vec<&str> = layers.iter().map(|layer| layer.name.as_str()).collect();
    assert_eq!(names, ["line", "shade", "face", "paper"]);
    assert_eq!(pixels(&document), before);
}

#[test]
fn a_group_that_changes_its_layers_stays_together() {
    let mut document = parts();
    let layers = vec![layer_named(&document, "face")];
    let name = "head".to_owned();
    edit(&mut document, Edit::GroupLayers { layers, name });
    let layer = layer_named(&document, "head");
    edit(
        &mut document,
        Edit::SetOpacity {
            layer,
            opacity: 0.5,
        },
    );
    assert!(matches!(
        refused(&mut document, Edit::Ungroup { layer }),
        Error::GroupLooks
    ));
}

#[test]
fn a_mask_shows_a_layer_only_in_its_region() {
    let mut document = opened_stack(
        "masked.psd",
        &stack(vec![
            ("paper", WHITE, BlendMode::Normal, 255),
            ("ink", RED, BlendMode::Normal, 255),
        ]),
    );
    let layer = layer_named(&document, "ink");
    let region = Region::rectangle(Area::new(1, 0, 1, 2));
    edit(
        &mut document,
        Edit::MaskLayer {
            layer,
            region: Some(region),
        },
    );
    let row = [WHITE, RED].concat();
    assert_eq!(pixels(&document), [row.clone(), row].concat());

    let path = folder("masked").join("masked.psd");
    document.save(&path, &Saving::new()).expect("it is saved");
    let mut document = Document::open(&path, &imaging()).expect("it opens again");
    assert!(document.layers()[0].masked);
    edit(
        &mut document,
        Edit::MaskLayer {
            layer,
            region: None,
        },
    );
    assert_eq!(pixels(&document), RED.repeat(4));
}

#[test]
fn a_group_is_seen_alone() {
    let mut document = parts();
    let layers = vec![layer_named(&document, "line")];
    let name = "lines".to_owned();
    edit(&mut document, Edit::GroupLayers { layers, name });
    let alone = document
        .alone(layer_named(&document, "lines"))
        .expect("the group");
    let alone = alone.to_rgba8().expect("its pixels");
    assert!(
        alone
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[3].abs_diff(90) <= 1)
    );
}
