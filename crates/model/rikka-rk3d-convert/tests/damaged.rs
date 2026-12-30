use rikka_model_core::Import;
use rikka_rk3d::Document;
use rikka_rk3d_convert::{FromModel, from_model, to_model};
use rikka_test_property::Property;

use crate::support::{FOX, asset, registry};

const POLYGONS: &str = "rikka-fbx/assets/polygons.fbx";

fn exercise(name: &str, bytes: Vec<u8>) {
    let Ok(model) = Import::named_bytes(name, bytes, registry()).run() else {
        return;
    };
    let Ok(held) = from_model(&model, &FromModel::new("Damaged")) else {
        return;
    };
    let document = held.document;
    let read = Document::from_bytes(&document.to_bytes().unwrap()).unwrap();
    assert_eq!(read.document, document);
    let _ = to_model(&document, None);
}

#[test]
fn damaged_models_become_sound_documents_or_none() {
    let originals = [FOX, POLYGONS].map(|name| (name, std::fs::read(asset(name)).unwrap()));
    Property::new().cases(48).check(
        |source| {
            let original = source.below(originals.len());
            (original, source.damage(&originals[original].1))
        },
        |(original, damaged)| exercise(originals[original].0, damaged.0),
    );
}
