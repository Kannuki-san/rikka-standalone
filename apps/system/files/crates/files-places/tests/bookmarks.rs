use files_core::Location;
use files_places::{add, remove, reorder};

#[test]
fn pins_leave_bookmarks_of_other_programs_as_they_were() {
    let config = tempfile::tempdir().expect("create temporary directory");
    unsafe { std::env::set_var("XDG_CONFIG_HOME", config.path()) };
    let file = config.path().join("gtk-3.0/bookmarks");
    std::fs::create_dir_all(file.parent().unwrap()).expect("create config directory");
    let theirs = "smb://server/share Office\nfile://nas/music\nfile:///mnt/a%2Db  Dash\n";
    std::fs::write(&file, theirs).expect("write bookmarks");
    let work = Location::from_path("/mnt/work");

    add(&work, None).expect("add bookmark");
    assert_eq!(
        std::fs::read_to_string(&file).expect("read bookmarks"),
        format!("{theirs}file:///mnt/work\n")
    );

    remove(&work).expect("remove bookmark");
    assert_eq!(
        std::fs::read_to_string(&file).expect("read bookmarks"),
        theirs
    );
}

#[test]
fn unreadable_bookmarks_are_not_replaced() {
    let config = tempfile::tempdir().expect("create temporary directory");
    unsafe { std::env::set_var("XDG_CONFIG_HOME", config.path()) };
    let file = config.path().join("gtk-3.0/bookmarks");
    std::fs::create_dir_all(file.parent().unwrap()).expect("create config directory");
    let theirs = b"file:///mnt/work Caf\xe9\n";
    std::fs::write(&file, theirs).expect("write bookmarks");

    add(&Location::from_path("/mnt/photos"), None).expect_err("refuse to add a bookmark");
    assert_eq!(std::fs::read(&file).expect("read bookmarks"), theirs);
}

#[test]
fn pins_share_gtk_bookmarks_file() {
    let config = tempfile::tempdir().expect("create temporary directory");
    unsafe { std::env::set_var("XDG_CONFIG_HOME", config.path()) };
    let file = config.path().join("gtk-3.0/bookmarks");
    std::fs::create_dir_all(file.parent().unwrap()).expect("create config directory");
    std::fs::write(&file, "file:///mnt/work Projects\n").expect("write bookmarks");
    let photos = Location::from_path("/home/eldo/写真");
    let work = Location::from_path("/mnt/work");

    add(&photos, None).expect("add bookmark");
    add(&photos, Some("Again")).expect("add bookmark");
    assert_eq!(
        std::fs::read_to_string(&file).expect("read bookmarks"),
        "file:///mnt/work Projects\nfile:///home/eldo/%E5%86%99%E7%9C%9F\n"
    );

    reorder(&photos, &work).expect("reorder bookmarks");
    assert_eq!(
        std::fs::read_to_string(&file).expect("read bookmarks"),
        "file:///home/eldo/%E5%86%99%E7%9C%9F\nfile:///mnt/work Projects\n"
    );

    remove(&photos).expect("remove bookmark");
    assert_eq!(
        std::fs::read_to_string(&file).expect("read bookmarks"),
        "file:///mnt/work Projects\n"
    );
}
