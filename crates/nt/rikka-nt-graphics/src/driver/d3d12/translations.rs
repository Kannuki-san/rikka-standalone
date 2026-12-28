use std::hash::BuildHasher as _;
use std::sync::Arc;

use rikka_nt_shader::{Adaptation, Compiled, Interface};
use rikka_sync::Mutex;
use rustc_hash::{FxBuildHasher, FxHashMap};

use crate::gpu::{Device, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Source<'a> {
    pub(super) code: &'a [u32],
    pub(super) interface: &'a Interface,
    pub(super) adaptation: &'a Adaptation,
}

#[derive(Debug)]
struct Translation {
    code: Box<[u32]>,
    interface: Interface,
    adaptation: Adaptation,
    compiled: Arc<Compiled>,
}

impl Translation {
    fn source(&self) -> Source<'_> {
        Source {
            code: &self.code,
            interface: &self.interface,
            adaptation: &self.adaptation,
        }
    }

    fn word_count(&self) -> usize {
        self.code.len() + self.compiled.spirv.len()
    }
}

type ByHash = FxHashMap<u64, Translation>;

struct Translations {
    recent: ByHash,
    recent_words: usize,
    older: ByHash,
}

static KEPT: Mutex<Translations> = Mutex::new(Translations {
    recent: ByHash::with_hasher(FxBuildHasher),
    recent_words: 0,
    older: ByHash::with_hasher(FxBuildHasher),
});

impl Translations {
    const MOST_RECENT_WORDS: usize = 8 << 20;

    fn find(&mut self, hash: u64, source: &Source<'_>) -> Option<Arc<Compiled>> {
        if let Some(older) = self.older.remove(&hash) {
            self.keep(hash, older);
        }
        let known = self.recent.get(&hash)?;
        (known.source() == *source).then(|| known.compiled.clone())
    }

    fn keep(&mut self, hash: u64, translation: Translation) {
        if self.recent_words >= Self::MOST_RECENT_WORDS {
            self.older = std::mem::take(&mut self.recent);
            self.recent_words = 0;
        }
        self.recent_words += translation.word_count();
        if let Some(before) = self.recent.insert(hash, translation) {
            self.recent_words -= before.word_count();
        }
    }
}

pub(super) fn translate(device: &Device, source: Source<'_>) -> Result<Arc<Compiled>, Error> {
    let hash = FxBuildHasher.hash_one(source);
    if let Some(known) = KEPT.lock().find(hash, &source) {
        return Ok(known);
    }
    let Source {
        code,
        interface,
        adaptation,
    } = source;
    let compiled = rikka_nt_shader::compile(code, interface, adaptation, device.processor());
    let spirv = compiled
        .as_ref()
        .map_or(&[][..], |compiled| &compiled.spirv);
    crate::driver::dump_shader(code, spirv, rikka_nt_shader::stage_of(code)?);
    let compiled = Arc::new(compiled?);
    let translation = Translation {
        code: code.into(),
        interface: interface.clone(),
        adaptation: adaptation.clone(),
        compiled: compiled.clone(),
    };
    KEPT.lock().keep(hash, translation);
    Ok(compiled)
}
