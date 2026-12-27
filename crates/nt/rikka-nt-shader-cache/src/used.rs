use std::fs::File;
use std::io::{self, Read};
use std::time::SystemTime;

use rikka_file_format::{BinaryFormat, Reader, Writer};
use rikka_sync::Mutex;
use rustc_hash::FxHashSet;

use crate::ShaderKey;
use crate::append::{append, rewrite};

const FORMAT: BinaryFormat = BinaryFormat::new("used shaders", *b"RKSHUSED");

#[derive(Debug)]
pub(crate) struct Used {
    keys: Mutex<FxHashSet<ShaderKey>>,
    file: Option<Mutex<File>>,
}

impl Used {
    pub(crate) fn open(mut file: File, now: SystemTime) -> io::Result<Self> {
        let is_writer = file.try_lock().is_ok();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let mut input = Reader::new(&bytes);
        let keys: FxHashSet<ShaderKey> = if FORMAT.read_header(&mut input).is_ok() {
            let (keys, _) = input.rest().as_chunks();
            keys.iter().copied().map(ShaderKey).collect()
        } else {
            FxHashSet::default()
        };
        if is_writer {
            let mut bytes = Vec::new();
            let mut out = Writer::new(&mut bytes);
            FORMAT.write_header(&mut out);
            keys.iter().for_each(|key| out.raw(&key.0));
            rewrite(&mut file, &bytes)?;
            file.set_modified(now)?;
        }
        Ok(Self {
            keys: Mutex::new(keys),
            file: is_writer.then(|| Mutex::new(file)),
        })
    }

    pub(crate) fn contains(&self, key: ShaderKey) -> bool {
        self.keys.lock().contains(&key)
    }

    pub(crate) fn insert(&self, key: ShaderKey) -> io::Result<()> {
        if !self.keys.lock().insert(key) {
            return Ok(());
        }
        match &self.file {
            Some(file) => append(&mut file.lock(), &key.0),
            None => Ok(()),
        }
    }
}
