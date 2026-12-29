mod google;

use std::fs;

use rikka_android_home::{Config, Home, Release};

fn release() -> Release {
    Release {
        name: "1-1".to_owned(),
        ..Release::pinned()
    }
}

#[test]
fn keeps_what_was_chosen() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::new(folder.path().join("home"), folder.path().join("run"));
    assert_eq!(home.config().unwrap(), Config::default());
    let changed = home
        .update(|config| config.starts_with_desktop = true)
        .unwrap();
    assert!(changed.starts_with_desktop);
    assert_eq!(home.config().unwrap(), changed);
}

#[test]
fn a_release_that_is_there_is_not_downloaded() {
    let folder = tempfile::tempdir().unwrap();
    let home = Home::new(folder.path().join("home"), folder.path().join("run"));
    let release = release();
    assert_eq!(home.system(&release), None);
    let there = folder.path().join("home/releases/1-1");
    fs::create_dir_all(&there).unwrap();
    let cancel = rikka_android_home::CancelToken::new();
    let installed = home
        .install(&release, &cancel, |_| panic!("something is downloaded"))
        .unwrap();
    assert_eq!(installed, there);
}

#[test]
fn the_pinned_release_names_its_file_and_digest() {
    let release = Release::pinned();
    assert!(release.url.contains(&release.name));
    assert_eq!(release.sha256.len(), 64);
}
