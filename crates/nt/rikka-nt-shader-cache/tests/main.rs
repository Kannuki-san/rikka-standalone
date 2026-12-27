use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rikka_nt_shader_cache::{BinaryPart, ShaderCache, ShaderKey, without_dictionary};

const DRIVER: &[u8] = b"driver 1";

fn open(folder: &Path) -> ShaderCache {
    ShaderCache::open(folder, DRIVER, "Game.exe").unwrap()
}

fn binary(number: u32) -> Vec<u8> {
    (0..5000u32)
        .flat_map(|word| (word.wrapping_mul(number) ^ word >> 3).to_le_bytes())
        .collect()
}

fn key(number: u32) -> ShaderKey {
    ShaderKey::of(&number.to_le_bytes())
}

fn fill(folder: &Path, count: u32) {
    let cache = open(folder);
    for number in 0..count {
        assert!(cache.keep(key(number), &binary(number)));
    }
}

fn file(folder: &Path, extension: &str) -> PathBuf {
    let paths = |folder: &Path| folder.read_dir().unwrap().map(|file| file.unwrap().path());
    let of_drivers = paths(folder).filter(|path| path.is_dir());
    let mut files = of_drivers
        .flat_map(|driver| paths(&driver))
        .chain(paths(folder));
    files
        .find(|file| file.extension().is_some_and(|known| known == extension))
        .unwrap()
}

fn found(folder: &Path, count: u32) -> Vec<bool> {
    let cache = open(folder);
    let found = |number| match cache.find(key(number)) {
        Some(kept) => kept == binary(number),
        None => false,
    };
    (0..count).map(found).collect()
}

#[test]
fn shaders_outlive_the_program() {
    let folder = tempfile::tempdir().unwrap();
    fill(folder.path(), 3);
    assert_eq!(found(folder.path(), 4), [true, true, true, false]);
    let other = ShaderCache::open(folder.path(), b"driver 2", "Game.exe").unwrap();
    assert!(!other.contains(key(0)));
}

#[test]
fn only_the_first_process_writes() {
    let folder = tempfile::tempdir().unwrap();
    let first = open(folder.path());
    assert!(first.keep(key(1), &binary(1)));
    let second = open(folder.path());
    assert_eq!(second.find(key(1)), Some(binary(1)));
    assert!(!second.keep(key(2), &binary(2)));
    assert!(first.keep(key(2), &binary(2)));
}

#[test]
fn what_a_crash_left_unfinished_is_not_found() {
    let folder = tempfile::tempdir().unwrap();
    fill(folder.path(), 3);
    let cut = |extension: &str, by: u64| {
        let file = OpenOptions::new()
            .write(true)
            .open(file(folder.path(), extension))
            .unwrap();
        file.set_len(file.metadata().unwrap().len() - by).unwrap();
    };
    cut("index", 5);
    assert_eq!(found(folder.path(), 3), [true, true, false]);
    fill(folder.path(), 3);
    cut("binaries", 1);
    assert_eq!(found(folder.path(), 3), [true, true, false]);
    fill(folder.path(), 3);
    assert_eq!(found(folder.path(), 3), [true; 3]);
}

#[test]
fn damaged_shaders_are_made_again() {
    let folder = tempfile::tempdir().unwrap();
    fill(folder.path(), 2);
    let path = file(folder.path(), "binaries");
    let binaries = OpenOptions::new().write(true).open(path).unwrap();
    binaries.write_all_at(&[0x5a; 64], 200).unwrap();
    let cache = open(folder.path());
    assert_eq!(cache.find(key(0)), None);
    assert!(cache.keep(key(0), &binary(0)));
    assert_eq!(cache.find(key(0)), Some(binary(0)));
    assert_eq!(cache.find(key(1)), Some(binary(1)));
    drop(cache);
    File::create(file(folder.path(), "index")).unwrap();
    assert_eq!(found(folder.path(), 2), [false; 2]);
}

#[test]
fn a_refused_shader_is_replaced() {
    let folder = tempfile::tempdir().unwrap();
    fill(folder.path(), 2);
    let cache = open(folder.path());
    cache.forget(key(0));
    assert!(!cache.contains(key(0)));
    assert!(cache.keep(key(0), &binary(7)));
    drop(cache);
    let again = open(folder.path());
    assert_eq!(again.find(key(0)), Some(binary(7)));
    assert_eq!(again.find(key(1)), Some(binary(1)));
}

#[test]
fn shaders_of_abandoned_programs_go() {
    let folder = tempfile::tempdir().unwrap();
    fill(folder.path(), 1);
    let long_ago = SystemTime::now() - Duration::from_hours(24 * 90);
    for extension in ["index", "binaries", "used"] {
        let file = File::open(file(folder.path(), extension)).unwrap();
        file.set_modified(long_ago).unwrap();
    }
    let _other = ShaderCache::open(folder.path(), b"driver 2", "Other.exe").unwrap();
    let mut left: Vec<_> = { folder.path().read_dir().unwrap() }
        .map(|file| file.unwrap().path().extension().map(ToOwned::to_owned))
        .collect();
    left.sort();
    assert_eq!(left, [None, Some("used".into())]);
}

#[test]
fn used_shaders_are_remembered() {
    let folder = tempfile::tempdir().unwrap();
    let cache = open(folder.path());
    cache.mark_used(key(1));
    cache.mark_used(key(1));
    cache.mark_used(key(2));
    drop(cache);
    let used = file(folder.path(), "used");
    let len = used.metadata().unwrap().len();
    let file = OpenOptions::new().write(true).open(used).unwrap();
    file.set_len(len - 3).unwrap();
    let again = open(folder.path());
    let other = ShaderCache::open(folder.path(), b"driver 2", "Game.exe").unwrap();
    let used = [1, 2, 3].map(|number| other.was_used(key(number)));
    assert_eq!(used.into_iter().filter(|used| *used).count(), 1);
    assert!(!again.was_used(key(3)));
}

fn part(key: u8, data: Vec<u8>) -> BinaryPart {
    BinaryPart {
        key: vec![key; 20],
        data,
    }
}

#[test]
fn shaders_need_no_dictionary() {
    let shader = |number: u32| -> Vec<u8> {
        (0..200u32)
            .flat_map(|word| ((word % 23 * 0x0101_0007) ^ (number * (word % 5))).to_le_bytes())
            .collect()
    };
    let samples: Vec<_> = (0..400).map(shader).collect();
    let dictionary = zstd::dict::from_samples(&samples, 4096).unwrap();
    let mut compressor = zstd::bulk::Compressor::with_dictionary(3, &dictionary).unwrap();
    let plain = shader(1000);
    let len = (plain.len() as u32).to_le_bytes();
    let compressed = [&len, compressor.compress(&plain).unwrap().as_slice()].concat();
    let told = vec![part(1, dictionary.clone()), part(2, compressed.clone())];
    let freed = without_dictionary(told).unwrap();
    assert_eq!(freed.len(), 1);
    assert_eq!(freed[0].key, [2; 20]);
    let (told_len, frame) = freed[0].data.split_at(4);
    assert_eq!(told_len, len);
    assert_eq!(zstd::bulk::decompress(frame, plain.len()).unwrap(), plain);

    let alone = vec![part(3, b"any form".to_vec())];
    assert_eq!(without_dictionary(alone.clone()).unwrap(), alone);
    let unknown = vec![part(1, dictionary), part(2, b"another form".to_vec())];
    assert!(without_dictionary(unknown).is_err());
}
