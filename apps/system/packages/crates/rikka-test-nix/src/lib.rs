use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rikka_sync::{Mutex, MutexGuard};

const PROGRAM: &str = "nix";
const FOLDER: &str = "FOLDER";

/// A shell script that stands in for `nix` on `PATH`, one test at a time.
#[derive(Debug)]
pub struct FakeNix {
    folder: &'static Path,
    _turn: MutexGuard<'static, ()>,
}

impl FakeNix {
    /// Installs the script, with `FOLDER` standing for its own empty folder.
    #[must_use]
    pub fn install(script: &str) -> Self {
        static TURN: Mutex<()> = Mutex::new(());
        let turn = TURN.lock();
        let folder = folder_on_path();
        for entry in std::fs::read_dir(folder)
            .expect("the folder lists")
            .flatten()
        {
            std::fs::remove_file(entry.path()).expect("the folder clears");
        }
        let program = folder.join(PROGRAM);
        let script = script.replace(FOLDER, &folder.display().to_string());
        std::fs::write(&program, script).expect("the script writes");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("the script becomes executable");
        Self {
            folder,
            _turn: turn,
        }
    }

    pub fn write(&self, name: &str, contents: impl AsRef<[u8]>) {
        std::fs::write(self.folder.join(name), contents).expect("the file writes");
    }

    #[must_use]
    pub fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.folder.join(name)).ok()
    }
}

fn folder_on_path() -> &'static Path {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let folder = std::env::temp_dir().join(format!("rikka-test-nix-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("the folder is made");
        let path = std::env::var_os("PATH").unwrap_or_default();
        let searched = std::iter::once(folder.clone()).chain(std::env::split_paths(&path));
        let joined = std::env::join_paths(searched).expect("PATH joins");
        unsafe { std::env::set_var("PATH", joined) };
        folder
    })
}
