use rikka_image::{Format, read};
use rikka_test_property::Property;

use crate::gradient::gradient;

const MOST_BYTES: u64 = 1 << 24;

#[test]
fn damaged_pictures_never_panic() {
    let mut originals: Vec<Vec<u8>> = Format::ALL
        .into_iter()
        .filter(|format| format.can_encode())
        .filter_map(|format| gradient(24, 17).encode(format).ok())
        .collect();
    let fixtures = std::fs::read_dir("tests/fixtures").unwrap();
    let mut fixtures: Vec<_> = fixtures.map(|entry| entry.unwrap().path()).collect();
    fixtures.sort_unstable();
    originals.extend(fixtures.iter().map(|path| std::fs::read(path).unwrap()));
    Property::new().cases(512).check(
        |source| {
            let original = source.below(originals.len());
            source.damage(&originals[original])
        },
        |damaged| {
            let _ = read(&damaged.0).probe();
            let _ = read(&damaged.0).max_alloc(MOST_BYTES).decode();
            let _ = read(&damaged.0).max_alloc(MOST_BYTES).animation();
        },
    );
}
