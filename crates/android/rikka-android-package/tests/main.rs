mod rotation;

use std::fs;
use std::path::{Path, PathBuf};

use rikka_android_package::{AppFiles, Error, Package, Selection, Value, unpack};
use rikka_archive::{ArchiveWriter, CreateOptions, Format};
use sha2::{Digest as _, Sha256};

const PROBE: &str = "tests/data/probe.apk";

fn phone() -> Selection {
    Selection {
        languages: vec![("en".to_owned(), None)],
        density: 320,
        sdk: 37,
        is_night: false,
    }
}

fn open(file: impl AsRef<Path>) -> Package {
    Package::open(file.as_ref(), &phone()).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn changed(name: &str, change: impl FnOnce(&mut Vec<u8>)) -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("changed.apk");
    let mut bytes = fs::read(name).unwrap();
    change(&mut bytes);
    fs::write(&file, bytes).unwrap();
    (folder, file)
}

fn place_of(bytes: &[u8], wanted: &[u8]) -> usize {
    let mut windows = bytes.windows(wanted.len());
    windows.position(|window| window == wanted).unwrap()
}

#[test]
fn a_package_tells_what_is_in_it() {
    let package = open(PROBE);
    let manifest = package.manifest();
    assert_eq!(manifest.package, "sh.rikka.probe");
    assert_eq!(manifest.application.min_sdk, 26);
    let launched = manifest.activities.iter().find(|activity| {
        let mut actions = activity.filters.iter().flat_map(|filter| &filter.actions);
        actions.any(|action| action.as_deref() == Some("android.intent.action.MAIN"))
    });
    let name = &launched.unwrap().info.component.item.name;
    assert_eq!(name.as_deref(), Some("sh.rikka.probe.ProbeActivity"));
    let label = manifest.application.item.label as u32;
    let label = package.resources().get(label, &phone());
    assert!(matches!(label, Some(Value::Text(_))), "{label:?}");
}

#[test]
fn a_whole_file_signature_is_checked() {
    let signers = open(PROBE).verify().unwrap();
    assert!(matches!(signers.as_slice(), [only] if only.scheme >= 2));
    let (_folder, file) = changed(PROBE, |bytes| {
        let at = place_of(bytes, b"classes.dex") + 200;
        bytes[at] ^= 1;
    });
    let changed = open(file);
    assert!(matches!(changed.verify(), Err(Error::Signature)));
    assert_eq!(changed.signers().unwrap(), signers);
}

#[test]
fn signatures_of_java_archives_are_checked_for_old_apps() {
    for (name, certificate) in [
        (
            "tests/data/signed_rsa.apk",
            "803af116a99ee710e1995b796c94c2a8ea359a1448dcfe02176e2969dad26b9d",
        ),
        (
            "tests/data/signed_ec.apk",
            "4a17fbef9d144e8b1afdfb8fb699256a43182f1778066b9691a79e329124d8a6",
        ),
    ] {
        let signers = open(name).verify().unwrap();
        let [signer] = signers.as_slice() else {
            panic!("{name} has {} signers", signers.len());
        };
        assert_eq!(signer.scheme, 1);
        assert_eq!(hex(&Sha256::digest(&signer.certificate)), certificate);

        let (_folder, file) = changed(name, |bytes| {
            let at = place_of(bytes, b"line.txthello") + 8;
            bytes[at] = b'j';
        });
        let refused = Package::open(&file, &phone()).and_then(|package| {
            package.verify()?;
            Ok(())
        });
        assert!(refused.is_err(), "{name} was changed");

        let (_folder, file) = changed(name, |bytes| {
            let at = place_of(bytes, b"META-INF/CERT.SF");
            bytes[at..at + 16].copy_from_slice(b"META-INF/CERT.XX");
            let last = bytes
                .windows(16)
                .rposition(|window| window == b"META-INF/CERT.SF");
            let last = last.unwrap();
            bytes[last..last + 16].copy_from_slice(b"META-INF/CERT.XX");
        });
        assert!(matches!(open(file).verify(), Err(Error::Unsigned)));
    }
}

#[test]
fn files_of_different_signers_do_not_mix() {
    let files = [PROBE, "tests/data/signed_rsa.apk"].map(PathBuf::from);
    let mixed = AppFiles::open(&files, &phone(), &["x86_64"]).unwrap();
    assert!(matches!(mixed.verify(), Err(Error::Mixed)));
    let own = AppFiles::open(&files[..1], &phone(), &["x86_64"]).unwrap();
    assert_eq!(own.files().count(), 1);
    assert!(own.processors().is_empty());
}

#[test]
fn an_app_of_several_files_is_taken_apart() {
    let folder = tempfile::tempdir().unwrap();
    let bundle = folder.path().join("app.xapk");
    let mut archive = ArchiveWriter::create_as(&bundle, Format::Zip, CreateOptions::new()).unwrap();
    for name in [
        "manifest.json",
        "splits/base.apk",
        "splits/config.en.apk",
        "standalones/old.apk",
        "Android/obb/a.b/main.1.a.b.obb",
    ] {
        archive.add_bytes(name, name.as_bytes()).unwrap();
    }
    archive.finish().unwrap();
    let parts = folder.path().join("parts");
    fs::create_dir(&parts).unwrap();
    let contents = unpack(&bundle, &parts).unwrap();
    let paths = |names: &[&str]| -> Vec<_> { names.iter().map(|name| parts.join(name)).collect() };
    assert_eq!(contents.packages, paths(&["base.apk", "config.en.apk"]));
    assert_eq!(contents.expansions, paths(&["main.1.a.b.obb"]));
    assert_eq!(
        unpack(Path::new(PROBE), &parts).unwrap().packages,
        [PathBuf::from(PROBE)]
    );
}
