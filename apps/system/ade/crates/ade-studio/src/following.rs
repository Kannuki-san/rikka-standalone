use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ade_watch::Watch;

/// How long files have to rest before they are read again.
const QUIET: Duration = Duration::from_millis(150);

/// Calls `changed`, from another thread, when something happens in the folders it is told to watch.
pub(crate) fn follow(changed: impl Fn() + Send + Sync + 'static) -> Watch {
    Watch::new(QUIET, Arc::new(move |_| changed()))
}

pub(crate) fn turn(watch: &mut Watch, files: impl Iterator<Item = impl AsRef<Path>>) {
    let folders = files.filter_map(|file| file.as_ref().parent().map(Path::to_path_buf));
    watch.set_folders(folders.collect());
}
