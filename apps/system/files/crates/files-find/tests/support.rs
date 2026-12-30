use files_core::Location;
use files_find::Query;

pub(crate) struct Sandbox(std::path::PathBuf);

impl Sandbox {
    pub(crate) fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("files-find-{name}"));
        std::fs::remove_dir_all(&path).ok();
        std::fs::create_dir_all(&path).expect("create directory");
        Self(path)
    }

    pub(crate) fn file(&self, relative: &str, contents: &[u8]) {
        let path = self.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create directory");
        }
        std::fs::write(path, contents).expect("write file");
    }

    pub(crate) fn root(&self) -> Location {
        Location::from_path(&self.0)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

pub(crate) fn named(name: &str) -> Query {
    Query {
        name: name.to_owned(),
        ..Query::default()
    }
}
