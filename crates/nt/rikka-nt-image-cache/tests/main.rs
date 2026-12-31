use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, SystemTime};

use rikka_nt_image_cache::ImageCache;

const DAY: Duration = Duration::from_hours(24);
const ROOMY: u64 = 1 << 20;

fn store(path: &Path, len: usize, days_unused: u32) {
    fs::create_dir_all(path.parent().expect("images live in a folder")).unwrap();
    fs::write(path, vec![0; len]).unwrap();
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - DAY * days_unused)
        .unwrap();
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn images_of_earlier_layouts_go_once_nobody_uses_them() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    store(&folder.join("loose"), 10, 2);
    store(&folder.join("layout-1/old"), 10, 2);
    store(&folder.join("layout-2/old"), 10, 2);
    store(&folder.join("layout-2/still-running"), 10, 0);
    store(&folder.join("layout-3/own"), 10, 2);

    ImageCache::open(folder, 3, ROOMY).unwrap();

    assert_eq!(names(folder), ["layout-2", "layout-3", "swept"]);
    assert_eq!(names(&folder.join("layout-2")), ["still-running"]);
    assert_eq!(names(&folder.join("layout-3")), ["own"]);
}

#[test]
fn least_recently_used_images_beyond_the_limit_go() {
    let folder = tempfile::tempdir().unwrap();
    let own = folder.path().join("layout-3");
    for (name, days_unused) in [
        ("today", 0),
        ("yesterday", 2),
        ("last-week", 7),
        ("ages-ago", 31),
    ] {
        store(&own.join(name), 100, days_unused);
    }

    ImageCache::open(folder.path(), 3, 250).unwrap();
    assert_eq!(names(&own), ["today", "yesterday"]);

    ImageCache::open(folder.path(), 3, 0).unwrap();
    assert_eq!(
        names(&own),
        ["today", "yesterday"],
        "a folder is swept once a day"
    );

    fs::remove_file(folder.path().join("swept")).unwrap();
    ImageCache::open(folder.path(), 3, 0).unwrap();
    assert_eq!(names(&own), ["today"], "what is in use stays");
}

#[test]
fn an_image_in_use_starts_its_month_again() {
    let folder = tempfile::tempdir().unwrap();
    let cache = ImageCache::open(folder.path(), 3, ROOMY).unwrap();
    let image = cache.place("game");
    store(&image, 10, 29);

    let opened = File::open(&image).unwrap();
    cache.note_use(&opened);

    let modified = opened.metadata().unwrap().modified().unwrap();
    assert!(modified.elapsed().unwrap() < DAY);
}
