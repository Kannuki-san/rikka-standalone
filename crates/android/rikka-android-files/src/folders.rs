use std::ffi::{CString, OsStr};
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt};
use std::path::{Path, PathBuf};

use rustix::fs::{XattrFlags, getxattr, setxattr};

use crate::rules::Owner;

const OWNER: &str = "user.rikka.android.owner";
const LONGEST_OWNER: usize = 255;

/// Where the shared files really are.
#[derive(Clone, Debug)]
pub struct Folders {
    base: PathBuf,
    /// Folders at the top that are kept elsewhere, by their names.
    elsewhere: Vec<(&'static str, PathBuf)>,
}

impl Folders {
    /// Files lie in `base`, except those in the folders of `elsewhere`.
    pub fn new(
        base: impl Into<PathBuf>,
        elsewhere: impl IntoIterator<Item = (&'static str, PathBuf)>,
    ) -> Self {
        Self {
            base: base.into(),
            elsewhere: elsewhere.into_iter().collect(),
        }
    }

    /// The names at the top that are kept elsewhere.
    pub fn tops(&self) -> impl Iterator<Item = &'static str> {
        self.elsewhere.iter().map(|(name, _)| *name)
    }

    /// Whether a path is one of the folders that are kept elsewhere, which stay
    /// where they are.
    pub(crate) fn is_fixed(&self, path: &Path) -> bool {
        self.elsewhere
            .iter()
            .any(|(name, _)| path == Path::new(name))
    }

    /// The shared path of a file that lies in one of the folders kept elsewhere.
    #[must_use]
    pub fn shared(&self, real: &Path) -> Option<PathBuf> {
        self.elsewhere.iter().find_map(|(name, folder)| {
            let below = real.strip_prefix(folder).ok()?;
            Some(Path::new(name).join(below))
        })
    }

    /// Where the file at a shared path really is.
    #[must_use]
    pub fn real(&self, path: &Path) -> PathBuf {
        let mut parts = path.components();
        let first = parts.next().map(|part| part.as_os_str());
        let known = self
            .elsewhere
            .iter()
            .find(|(name, _)| first == Some(OsStr::new(name)));
        match known {
            Some((_, folder)) => folder.join(parts.as_path()),
            None => self.base.join(path),
        }
    }
}

pub(crate) fn owner(file: &Path) -> Option<Owner> {
    let mut bytes = [0; LONGEST_OWNER];
    let len = getxattr(file, OWNER, &mut bytes[..]).ok()?;
    let name = std::str::from_utf8(&bytes[..len]).ok()?;
    Some(Owner(name.to_owned()))
}

/// Notes which app made a file, where the file system can keep that.
pub(crate) fn set_owner(file: &Path, owner: Option<&Owner>) {
    let Some(Owner(name)) = owner else {
        return;
    };
    if let Err(error) = setxattr(file, OWNER, name.as_bytes(), XattrFlags::empty()) {
        tracing::debug!(%error, ?file, "nobody knows who made file");
    }
}

/// The name in a folder that differs from a wanted one by its case only, as
/// programs of Android make no difference.
pub(crate) fn other_case(folder: &Path, name: &OsStr) -> Option<Vec<u8>> {
    let wanted = name.to_str()?.to_lowercase();
    let entries = fs::read_dir(folder).ok()?;
    entries
        .flatten()
        .map(|entry| entry.file_name())
        .find(|known| {
            known
                .to_str()
                .is_some_and(|known| known.to_lowercase() == wanted)
        })
        .map(OsStringExt::into_vec)
}

pub(crate) fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}
