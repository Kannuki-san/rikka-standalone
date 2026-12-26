use std::fs::Metadata;
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use rikka_file_format::JsonFormat;
use serde::{Deserialize, Serialize};

use crate::error::{At, Result};

const FORMAT: JsonFormat = JsonFormat::new("rikka-windows-acquaintances");
const REMEMBERED: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Acquaintance {
    path: PathBuf,
    len: u64,
    seconds: i64,
    nanoseconds: i64,
}

impl Acquaintance {
    fn of(path: &Path) -> io::Result<Self> {
        let path = path.canonicalize()?;
        let metadata: Metadata = path.metadata()?;
        Ok(Self {
            path,
            len: metadata.len(),
            seconds: metadata.mtime(),
            nanoseconds: metadata.mtime_nsec(),
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Acquaintances {
    pub(crate) file: PathBuf,
}

impl Acquaintances {
    fn all(&self) -> Result<Vec<Acquaintance>> {
        match FORMAT.load(&self.file) {
            Err(rikka_file_format::Error::Read { source, .. })
                if source.kind() == io::ErrorKind::NotFound =>
            {
                Ok(Vec::new())
            }
            Err(error @ rikka_file_format::Error::Read { .. }) => Err(error.into()),
            Err(error) => {
                tracing::warn!(%error, "forgot which files may run");
                Ok(Vec::new())
            }
            known => Ok(known?),
        }
    }

    pub(crate) fn knows(&self, path: &Path) -> bool {
        Acquaintance::of(path).is_ok_and(|file| self.all().is_ok_and(|all| all.contains(&file)))
    }

    pub(crate) fn remember(&self, path: &Path) -> Result<()> {
        let file = Acquaintance::of(path).at(path)?;
        let mut all = self.all()?;
        all.retain(|known| known.path != file.path);
        all.insert(0, file);
        all.truncate(REMEMBERED);
        Ok(FORMAT.save(&self.file, &all)?)
    }
}
