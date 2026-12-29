use std::path::PathBuf;
use std::{fs, io};

use rikka_sync::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Result;

#[derive(Debug)]
pub(crate) struct Store {
    file: PathBuf,
    stored: Mutex<Option<Vec<u8>>>,
}

impl Store {
    pub(crate) fn open<T: DeserializeOwned + Default>(file: PathBuf) -> Result<(Self, T)> {
        let stored = match fs::read(&file) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let value = match &stored {
            Some(bytes) => serde_json::from_slice(bytes)?,
            None => T::default(),
        };
        let stored = Mutex::new(stored);
        Ok((Self { file, stored }, value))
    }

    pub(crate) fn save(&self, value: &impl Serialize) -> Result<()> {
        let bytes = serde_json::to_vec(value)?;
        let mut stored = self.stored.lock();
        if stored.as_ref() != Some(&bytes) {
            rikka_fs::Replace::new(&self.file).private().write(&bytes)?;
            *stored = Some(bytes);
        }
        Ok(())
    }

    pub(crate) fn keep(&self, value: &impl Serialize) {
        if let Err(error) = self.save(value) {
            tracing::error!(%error, file = %self.file.display(), "failed to keep state");
        }
    }
}
