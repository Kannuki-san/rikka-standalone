use std::collections::BTreeMap;
use std::fs;

use rikka_rk3d::{
    Condition, Digest, Document, Error, Loaded, Overwrite, PartialDocument, Reader, Salvaged,
};
use rikka_strict_zip::{Packed, Writer};
use rikka_test_property::{Source, check};

use crate::support::{forged, key, part, sample};

const FINGERPRINT: &str = "441baed7f309eacb48cf7f6d30f3638e157ff95368b10c95b038aaf414eee9d4";

#[test]
fn reads_back_what_was_written() {
    let document = sample();
    let bytes = document.to_bytes().unwrap();
    let Loaded {
        document: read,
        fingerprint,
    } = Document::from_bytes(&bytes).unwrap();
    assert_eq!(read, document);
    assert_eq!(fingerprint, document.fingerprint().unwrap());
    assert_eq!(read.to_bytes().unwrap(), bytes);
}

#[test]
fn pins_of_a_map_are_kept_through_edits_and_files() {
    let mut document = sample();
    let torso = document.part_mut(&part("body/torso")).unwrap();
    let mut edited = torso.mesh.to_polymesh();
    let map = torso.mesh.uv_maps[0].key.to_string();
    edited.uv_pins_mut(&map)[3] = true;
    torso.mesh = torso.mesh.with_edits(&edited).unwrap();
    let pins = torso.mesh.uv_maps[0].pins.clone();
    assert_eq!(pins.iter().filter(|&&pin| pin == 1).count(), 2);
    assert!(torso.mesh.to_polymesh().uv_pins(&map).unwrap()[3]);
    let read = Document::from_bytes(&document.to_bytes().unwrap()).unwrap();
    assert_eq!(read.document, document);

    let torso = document.part_mut(&part("body/torso")).unwrap();
    edited.uv_pins_mut(&map)[3] = false;
    torso.mesh = torso.mesh.with_edits(&edited).unwrap();
    assert_eq!(document, sample());
}

#[test]
fn layout_of_the_sample_is_pinned() {
    assert_eq!(sample().fingerprint().unwrap().to_string(), FINGERPRINT);
}

#[test]
fn every_changed_byte_is_refused_or_harmless() {
    let mut document = sample();
    document.outfits.clear();
    document.info.default_outfit = None;
    document.approvals.clear();
    let bytes = document.to_bytes().unwrap();
    let fingerprint = document.fingerprint().unwrap();
    let place = |source: &mut Source| (source.below(bytes.len()), source.int(1..=255u8));
    check(place, |(at, flip)| {
        let mut damaged = bytes.clone();
        damaged[at] ^= flip;
        if let Ok(read) = Document::from_bytes(&damaged) {
            assert_eq!(read.fingerprint, fingerprint, "byte {at}");
        }
    });
}

fn replace(bytes: &mut Vec<u8>, from: &str, to: &str) {
    let text = String::from_utf8(std::mem::take(bytes)).unwrap();
    *bytes = text.replacen(from, to, 1).into_bytes();
}

#[test]
fn no_way_in_accepts_contradictions_whose_hashes_fit() {
    type Forge = fn(&mut Vec<u8>);
    let cases: &[(&str, &str, Forge)] = &[
        ("shape without room", "body/body.json", |bytes| {
            replace(bytes, "\"max\": 1.0", "\"max\": -1.0");
        }),
        (
            "morph without room",
            "body/parts/torso/part.json",
            |bytes| {
                replace(bytes, "\"max\": 1.0", "\"max\": -1.0");
            },
        ),
        (
            "corner without point",
            "body/parts/torso/mesh/corners.bin",
            |bytes| bytes[3] = 0x7f,
        ),
        (
            "negative zero",
            "body/parts/torso/mesh/positions.bin",
            |bytes| {
                let zero = bytes.chunks(4).position(|value| value == [0; 4]).unwrap();
                bytes[zero * 4 + 3] = 0x80;
            },
        ),
        (
            "times that fall",
            "animations/nod/channels/head-rotation/times.bin",
            |bytes| bytes[..4].copy_from_slice(&2.0f32.to_le_bytes()),
        ),
    ];
    for (name, path, forge) in cases {
        let file = forged(path, forge);
        assert!(Document::from_bytes(&file).is_err(), "{name}");
        for outfit in [None, Some(&key("summer"))] {
            let read = Reader::from_source(&file[..]).and_then(|reader| reader.read_outfit(outfit));
            assert!(read.is_err(), "{name}");
        }
    }
}

#[test]
fn what_cannot_be_read_is_not_written() {
    let mut document = sample();
    document.info.name = "x".repeat(64 << 20);
    assert!(matches!(document.to_bytes(), Err(Error::Entry { .. })));
}

#[test]
fn floats_keep_their_bits_through_json() {
    check(
        |source| f32::from_bits(source.int(0..=u32::MAX)),
        |value| {
            if !value.is_finite() || value == 0.0 {
                return;
            }
            let mut document = sample();
            document.body.skeleton.bones[0].translation.x = value;
            let bytes = document.to_bytes().unwrap();
            let read = Document::from_bytes(&bytes).unwrap().document;
            assert_eq!(
                read.body.skeleton.bones[0].translation.x.to_bits(),
                value.to_bits()
            );
        },
    );
}

#[test]
fn save_refuses_a_file_changed_meanwhile() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("model.rk3d");
    let mut document = sample();
    let first = document.save(&path, Overwrite::Never).unwrap();
    assert!(document.save(&path, Overwrite::Never).is_err());

    document.info.name = "ours".to_owned();
    let second = document.save(&path, Overwrite::Unchanged(first)).unwrap();
    document.info.name = "theirs".to_owned();
    let refused = document.save(&path, Overwrite::Unchanged(first));
    assert!(matches!(refused, Err(Error::Changed { .. })));
    assert_eq!(Document::load(&path).unwrap().fingerprint, second);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn one_outfit_reads_without_the_others() {
    let bytes = sample().to_bytes().unwrap();
    let reader = Reader::from_source(&bytes[..]).unwrap();
    let names: Vec<(&str, &str)> = reader
        .outfits()
        .map(|(key, name)| (key.as_str(), name))
        .collect();
    assert_eq!(names, [("summer", "夏服"), ("uniform", "制服")]);
    let partial: PartialDocument = reader.read_outfit(Some(&key("summer"))).unwrap();
    let document = partial.document();
    assert!(document.part(&part("summer/short-sleeve")).is_some());
    assert!(document.part(&part("uniform/skirt")).is_some());
    assert!(document.part(&part("uniform/tie")).is_none());
    let resolved = document.resolve(Some(&key("summer"))).unwrap();
    let expected = sample().resolve(Some(&key("summer"))).unwrap();
    assert_eq!(resolved.parts, expected.parts);
    assert_eq!(resolved.morphs, expected.morphs);
}

#[test]
fn one_outfit_reads_with_what_its_parts_require() {
    let mut document = sample();
    let summer = document.outfits.get_mut(&key("summer")).unwrap();
    summer.definition.remove.clear();
    let bytes = document.to_bytes().unwrap();
    let reader = Reader::from_source(&bytes[..]).unwrap();
    let partial = reader.read_outfit(Some(&key("summer"))).unwrap();
    let shirt = part("uniform/shirt");
    assert_eq!(partial.document().part(&shirt), document.part(&shirt));
}

#[test]
fn an_outfit_is_shown_without_its_cages_and_lighter_versions() {
    let document = sample();
    let skirt = document.part(&part("uniform/skirt")).unwrap();
    assert!(skirt.construction.is_some());
    let mut bytes = document.to_bytes().unwrap();
    damage(&mut bytes, "outfits/uniform/parts/skirt/cage/positions.bin");
    let reader = Reader::from_source(&bytes[..]).unwrap();
    assert!(reader.read().is_err());
    let partial = reader.read_outfit(Some(&key("uniform"))).unwrap();
    let shown = partial.document().part(&part("uniform/skirt")).unwrap();
    assert_eq!(shown.mesh, skirt.mesh);
    assert!(shown.construction.is_none() && shown.levels.is_empty());
}

fn damage(file: &mut [u8], entry: &str) {
    let at = file
        .windows(entry.len())
        .position(|window| window == entry.as_bytes())
        .unwrap();
    file[at + entry.len() + 2] ^= 0xff;
}

#[test]
fn salvage_keeps_the_channels_that_are_whole() {
    let mut bytes = sample().to_bytes().unwrap();
    damage(
        &mut bytes,
        "animations/nod/channels/head-rotation/values.bin",
    );
    let (rebuilt, dropped) = Salvaged::from_bytes(&bytes).rebuild().unwrap();
    let channels = &rebuilt.animations[&key("nod")].channels;
    assert_eq!(channels[..], sample().animations[&key("nod")].channels[1..]);
    let lost = "animations/nod/animation.json head-rotation".to_owned();
    assert!(dropped.contains(&lost), "{dropped:?}");
}

#[test]
fn salvage_drops_only_what_contradicts_itself() {
    let times = "animations/nod/channels/head-rotation/times.bin";
    let falling = forged(times, |bytes| {
        bytes[..4].copy_from_slice(&2.0f32.to_le_bytes());
    });
    let (rebuilt, dropped) = Salvaged::from_bytes(&falling).rebuild().unwrap();
    assert_eq!(rebuilt.animations[&key("nod")].channels.len(), 1);
    assert_eq!(dropped, ["animations/nod/animation.json head-rotation"]);

    let image = "outfits/uniform/images/cloth.jpg";
    let mislabelled = forged(image, |bytes| *bytes = crate::support::PNG.to_vec());
    let (rebuilt, dropped) = Salvaged::from_bytes(&mislabelled).rebuild().unwrap();
    let uniform = &rebuilt.outfits[&key("uniform")];
    assert!(uniform.materials.images.is_empty());
    assert!(dropped.contains(&image.to_owned()), "{dropped:?}");
}

#[test]
fn salvage_names_what_it_cannot_place() {
    let mut bytes = sample().to_bytes().unwrap();
    damage(&mut bytes, "body/materials.json");
    let (_, dropped) = Salvaged::from_bytes(&bytes).rebuild().unwrap();
    assert!(
        dropped.contains(&"body/images/cloth.png".to_owned()),
        "{dropped:?}"
    );

    let mut bytes = sample().to_bytes().unwrap();
    damage(&mut bytes, "model.json");
    let (_, dropped) = Salvaged::from_bytes(&bytes).rebuild().unwrap();
    assert!(dropped.contains(&"model.json".to_owned()), "{dropped:?}");
}

#[test]
fn nothing_is_salvaged_from_a_foreign_file() {
    let mut writer = Writer::new(Vec::new(), "application/x-other").unwrap();
    writer.add("notes.txt", &Packed::stored(b"hello")).unwrap();
    let archive = writer.finish().unwrap();
    for file in [&b"not a model"[..], &archive] {
        let salvaged = Salvaged::from_bytes(file);
        assert!(matches!(salvaged.rebuild(), Err(Error::NothingLeft)));
    }
}

#[test]
fn salvage_keeps_what_does_not_depend_on_the_damage() {
    let document = sample();
    let mut bytes = document.to_bytes().unwrap();
    damage(&mut bytes, "outfits/uniform/parts/skirt/mesh/positions.bin");
    assert!(Document::from_bytes(&bytes).is_err());

    let salvaged = Salvaged::from_bytes(&bytes);
    let lost: Vec<&String> = salvaged
        .conditions()
        .iter()
        .filter(|(_, condition)| **condition == Condition::Lost)
        .map(|(name, _)| name)
        .collect();
    assert_eq!(lost, ["outfits/uniform/parts/skirt/mesh/positions.bin"]);
    let (rebuilt, dropped) = salvaged.rebuild().unwrap();
    assert!(!dropped.is_empty());
    assert!(rebuilt.part(&part("uniform/skirt")).is_none());
    assert_eq!(
        rebuilt.part(&part("uniform/shirt")),
        document.part(&part("uniform/shirt"))
    );
    assert!(rebuilt.to_bytes().is_ok());
}

#[test]
fn salvage_survives_a_cut_file() {
    let bytes = sample().to_bytes().unwrap();
    for share in [3, 5, 9] {
        let cut = &bytes[..bytes.len() * share / 10];
        let (rebuilt, dropped) = Salvaged::from_bytes(cut).rebuild().unwrap();
        assert!(!dropped.is_empty() || rebuilt == sample());
        rebuilt.to_bytes().unwrap();
    }
}

#[test]
fn images_must_be_what_they_are_said_to_be() {
    let mut document = sample();
    let image = document
        .body
        .materials
        .images
        .get_mut(&key("cloth"))
        .unwrap();
    image.bytes = crate::support::JPEG.into();
    let refused = document.to_bytes();
    assert!(matches!(refused, Err(Error::Invalid(_))));
}

#[test]
fn pieces_make_the_same_document_again() {
    let document = sample();
    let pieces = document.pieces().unwrap();
    assert_eq!(pieces.fingerprint, document.fingerprint().unwrap());
    let fingerprint = pieces.fingerprint;
    let held: BTreeMap<Digest, Vec<u8>> = pieces
        .entries
        .into_iter()
        .map(|(path, (digest, bytes))| {
            assert_eq!(digest, Digest::from_bytes(&bytes), "{path}");
            (digest, bytes.into_owned())
        })
        .collect();
    let rebuilt =
        Document::from_pieces(fingerprint, |digest| Ok::<_, Error>(held[digest].clone())).unwrap();
    assert_eq!(rebuilt.document, document);
    assert_eq!(rebuilt.fingerprint, document.fingerprint().unwrap());
}
