use std::collections::BTreeMap;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use ade_works::Works;
use rikka_file_edit::{History, Snapshot};
use rikka_fs::Stamp;
use rikka_tool::{Answer, Function, Handler, Progress, Reply, ToolKit, Value};

use crate::hosted::Inner;
use crate::usage::Usage;

/// The largest file kept as it was. A finished film can be exported again.
const LARGEST: u64 = 256 << 20;

/// A tool of an app that leaves its files as they were in the conversation's history, so that
/// going back in the conversation puts them back too.
struct Recorded {
    function: Function,
    kit: String,
    owner: Weak<Inner>,
    usage: Arc<Usage>,
}

pub(crate) fn recorded(kit: &ToolKit, owner: &Weak<Inner>, usage: &Arc<Usage>) -> ToolKit {
    let functions = kit.functions().iter().map(|function| {
        let recorded = Recorded {
            function: function.clone(),
            kit: kit.name().to_owned(),
            owner: owner.clone(),
            usage: Arc::clone(usage),
        };
        let tool = function.tool().clone();
        match function.is_lasting() {
            true => Function::new(tool, recorded).survives_compaction(),
            false => Function::new(tool, recorded),
        }
    });
    ToolKit::new(kit.name())
        .with_description(kit.description())
        .with_instructions(kit.instructions())
        .with_functions(functions)
}

impl Handler for Recorded {
    fn call(&self, input: Value) -> Answer {
        self.call_reporting(input, Progress::unfollowed())
    }

    fn call_reporting(&self, input: Value, progress: Progress) -> Answer {
        let (function, owner, kit) = (self.function.clone(), self.owner.clone(), self.kit.clone());
        let usage = Arc::clone(&self.usage);
        Box::pin(async move {
            usage
                .attend(&kit, recording(&function, &owner, &kit, input, progress))
                .await
        })
    }
}

async fn recording(
    function: &Function,
    owner: &Weak<Inner>,
    kit: &str,
    input: Value,
    progress: Progress,
) -> Result<Reply, String> {
    let Some(inner) = owner.upgrade() else {
        return function.call_reporting(input, progress).await;
    };
    let Some(history) = inner.history() else {
        drop(inner);
        return function.call_reporting(input, progress).await;
    };
    let mut named: Vec<PathBuf> = named(&input).into_iter().collect();
    named.extend(inner.documents(kit).await);
    let works = Works::of(inner.root());
    drop(inner);
    let earlier = tokio::task::spawn_blocking(move || Earlier::look(works, named, history)).await;
    let answer = function.call_reporting(input, progress).await;
    let recorded = tokio::task::spawn_blocking(move || drop(earlier));
    if let Err(error) = recorded.await {
        tracing::warn!(%error, "what an app changed is not in the history");
    }
    answer
}

/// The file a call names as its target.
fn named(input: &Value) -> Option<PathBuf> {
    let path = PathBuf::from(input.get("path")?.as_str()?);
    path.is_absolute().then_some(path)
}

/// What stood at a path before a call.
enum Before {
    Nothing,
    /// Still reads what the file held, since a file is changed by putting another in its place.
    File(Stamp, File),
    /// Going back leaves such a file alone.
    Unknown,
}

impl Before {
    fn of(path: &Path) -> Before {
        let opened = File::open(path).and_then(|file| Ok((file.metadata()?, file)));
        match opened {
            Ok((metadata, file)) => Before::File(Stamp::from(&metadata), file),
            Err(error) if error.kind() == ErrorKind::NotFound => Before::Nothing,
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "a file cannot be kept as it is");
                Before::Unknown
            }
        }
    }
}

/// The files an app may change, as they are before a call. Dropping it records those that changed,
/// also when the call was given up.
struct Earlier {
    works: Works,
    history: History,
    checkpoint: u64,
    files: BTreeMap<PathBuf, Before>,
    /// Every working file is among `files`, so that others are new.
    is_complete: bool,
}

impl Earlier {
    fn look(works: Works, named: Vec<PathBuf>, history: History) -> Earlier {
        let listed = works.files().inspect_err(unlisted);
        let is_complete = listed.is_ok();
        let files = listed
            .unwrap_or_default()
            .into_iter()
            .chain(named)
            .map(|path| {
                let before = Before::of(&path);
                (path, before)
            })
            .collect();
        Earlier {
            works,
            checkpoint: history.checkpoint(),
            history,
            files,
            is_complete,
        }
    }

    fn record(&mut self) {
        if self.is_complete {
            let listed = self.works.files().inspect_err(unlisted);
            for path in listed.unwrap_or_default() {
                self.files.entry(path).or_insert(Before::Nothing);
            }
        }
        for (path, before) in &mut self.files {
            if let Err(error) = record(&self.history, self.checkpoint, path, before) {
                tracing::warn!(error, path = %path.display(), "an earlier state is lost");
            }
        }
    }
}

impl Drop for Earlier {
    fn drop(&mut self) {
        self.record();
    }
}

fn unlisted(error: &std::io::Error) {
    tracing::warn!(%error, "the working files cannot be listed");
}

fn record(
    history: &History,
    checkpoint: u64,
    path: &Path,
    before: &mut Before,
) -> Result<(), String> {
    let now = Stamp::of(path).map_err(|error| error.to_string())?;
    let bytes = match before {
        Before::Unknown => return Ok(()),
        Before::Nothing if now.is_none() => return Ok(()),
        Before::File(stamp, _) if now == Some(*stamp) => return Ok(()),
        Before::Nothing => None,
        Before::File(_, file) => Some(contents(file).map_err(|error| error.to_string())?),
    };
    let snapshot = bytes.as_deref().map(|bytes| Snapshot {
        bytes,
        executable: false,
    });
    history
        .record_at(checkpoint, [(path, snapshot)])
        .map_err(|error| error.to_string())
}

fn contents(file: &mut File) -> std::io::Result<Vec<u8>> {
    let length = file.metadata()?.len();
    if length > LARGEST {
        return Err(std::io::Error::other(format!(
            "{length} bytes are too many"
        )));
    }
    let mut bytes = Vec::with_capacity(length as usize);
    file.rewind()?;
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}
