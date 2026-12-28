use std::fs;
use std::path::{Path, PathBuf};

use rikka_nt_layers::{Foundation, Layers};
use rustix::io::Errno;
use tempfile::TempDir;

struct Place {
    folder: TempDir,
    layers: Layers,
}

fn open(folder: &Path) -> Layers {
    let base = Foundation {
        drive: folder.join("base"),
        descriptors: folder.join("descriptors"),
        removed: folder.join("removed"),
    };
    Layers::new(folder.join("top"), Some(base))
}

impl Place {
    fn new() -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        let base = folder.path().join("base");
        fs::create_dir_all(base.join("Windows/System32/drivers")).expect("folders");
        fs::create_dir_all(base.join("Users/Default")).expect("folders");
        fs::create_dir_all(base.join("ProgramData/Maker")).expect("folders");
        fs::write(base.join("Windows/System32/a.dll"), "a").expect("a file");
        fs::write(base.join("Windows/System32/b.dll"), "b").expect("a file");
        fs::write(base.join("ProgramData/Maker/c.txt"), "c").expect("a file");
        std::os::unix::fs::symlink("../ProgramData/", base.join("Users/All Users"))
            .expect("a link");
        fs::create_dir(folder.path().join("top")).expect("a folder");
        let layers = open(folder.path());
        Self { folder, layers }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join("top").join(path)
    }

    fn base(&self, path: &str) -> PathBuf {
        self.folder.path().join("base").join(path)
    }

    fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.layers.actual(&self.path(path))).ok()
    }

    fn names(&self, path: &str) -> Vec<String> {
        let entries = self.layers.entries(&self.path(path)).expect("a folder");
        let names = entries.into_iter().map(|entry| entry.name);
        names
            .map(|name| name.to_string_lossy().into_owned())
            .collect()
    }
}

#[test]
fn unchanged_files_are_those_of_the_base() {
    let place = Place::new();
    assert_eq!(place.read("Windows/System32/a.dll").as_deref(), Some("a"));
    assert!(place.layers.is_unchanged(&place.path("Windows")));
    assert!(!place.layers.exists(&place.path("Windows/none")));
    let known = place.layers.known_as(place.base("Windows/System32/a.dll"));
    assert_eq!(known, place.path("Windows/System32/a.dll"));
}

#[test]
fn changes_leave_the_base_alone() {
    let place = Place::new();
    let library = place.path("Windows/System32/a.dll");
    place.layers.bring_up(&library).expect("a copy");
    fs::write(&library, "mine").expect("the copy is written");
    assert_eq!(
        place.read("Windows/System32/a.dll").as_deref(),
        Some("mine")
    );
    let own = fs::read_to_string(place.base("Windows/System32/a.dll"));
    assert_eq!(own.expect("the file of the base"), "a");
    fs::write(place.path("Windows/System32/new.dll"), "new").expect("a file");
    let names = place.names("Windows/System32");
    assert_eq!(names, ["a.dll", "b.dll", "drivers", "new.dll"]);
}

#[test]
fn removed_files_stay_removed() {
    let place = Place::new();
    let library = place.path("Windows/System32/a.dll");
    place.layers.remove_file(&library).expect("it is removed");
    assert!(!place.layers.exists(&library));
    assert_eq!(place.names("Windows/System32"), ["b.dll", "drivers"]);
    assert!(!open(place.folder.path()).exists(&library));
    place.layers.prepare(&library).expect("folders");
    fs::write(&library, "again").expect("a file");
    assert_eq!(
        place.read("Windows/System32/a.dll").as_deref(),
        Some("again")
    );
    place.layers.remove_file(&library).expect("it is removed");
    assert!(!place.layers.exists(&library));
}

#[test]
fn folders_made_anew_are_empty() {
    let place = Place::new();
    let folder = place.path("ProgramData/Maker");
    let full = place.layers.remove_folder(&folder);
    assert_eq!(full, Err(Errno::NOTEMPTY));
    place
        .layers
        .remove_file(&folder.join("c.txt"))
        .expect("the file is removed");
    place.layers.remove_folder(&folder).expect("it is removed");
    assert!(!place.layers.exists(&folder));
    place.layers.prepare(&folder).expect("folders");
    fs::create_dir(&folder).expect("a folder");
    assert!(place.names("ProgramData/Maker").is_empty());
}

#[test]
fn moved_folders_take_everything_along() {
    let place = Place::new();
    let (from, to) = (place.path("Windows/System32"), place.path("Old"));
    place.layers.rename(&from, &to).expect("it is moved");
    assert!(!place.layers.exists(&from));
    assert_eq!(place.names("Old"), ["a.dll", "b.dll", "drivers"]);
    assert_eq!(place.read("Old/b.dll").as_deref(), Some("b"));
}

#[test]
fn links_of_the_base_lead_to_changes_as_well() {
    let place = Place::new();
    let file = place.path("ProgramData/Maker/c.txt");
    place.layers.bring_up(&file).expect("a copy");
    fs::write(&file, "mine").expect("the copy is written");
    let linked = place.path("Users/All Users/Maker/c.txt");
    assert_eq!(place.layers.direct(&linked), file);
    let link = place.path("Users/All Users");
    assert_eq!(place.layers.followed(&link), place.path("ProgramData"));
}

#[test]
fn drives_without_a_base_are_plain_folders() {
    let folder = tempfile::tempdir().expect("a folder");
    let layers = Layers::new(folder.path().to_owned(), None);
    let file = folder.path().join("file");
    fs::write(&file, "text").expect("a file");
    assert!(layers.exists(&file) && !layers.is_unchanged(&file));
    layers.remove_file(&file).expect("it is removed");
    assert!(!layers.exists(&file));
}
