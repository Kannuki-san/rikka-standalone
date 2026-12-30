use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rikka_model::rk3d::FromFile;
use rikka_model::{ModelFile, Progress, registry};
use rikka_rk3d::Overwrite;
use rikka_types::{CancelToken, Flow};

use crate::error::ConvertError;
use crate::landing::Landing;
use crate::progress::Watch;

const READ_SHARE: f32 = 0.8;

pub(crate) fn convert_model(
    source: &Path,
    folder: &Path,
    name: &str,
    watch: &Watch,
) -> Result<PathBuf, ConvertError> {
    let cancel = CancelToken::new();
    let converted = FromFile::new(&ModelFile::new(source), registry())
        .cancel(cancel.clone())
        .progress(reporting(watch, &cancel))
        .convert()?;
    for warning in &converted.warnings {
        tracing::info!(%warning, source = %source.display(), "model conversion warning");
    }
    advance(watch, READ_SHARE)?;
    let landing = Landing::file(folder, name);
    converted.document.save(landing.draft(), Overwrite::Never)?;
    advance(watch, 1.0)?;
    Ok(landing.settle()?)
}

fn advance(watch: &Watch, reached: f32) -> Result<(), ConvertError> {
    match watch.reached(reached) {
        Flow::Cancel => Err(ConvertError::Cancelled),
        Flow::Continue => Ok(()),
    }
}

fn reporting(watch: &Watch, cancel: &CancelToken) -> impl Fn(Progress) + Send + Sync + 'static {
    let watch = watch.clone();
    let cancel = cancel.clone();
    let furthest = AtomicU32::new(0.0f32.to_bits());
    move |progress: Progress| {
        let reached = READ_SHARE * progress.fraction;
        let shown = f32::from_bits(furthest.fetch_max(reached.to_bits(), Ordering::Relaxed));
        if watch.reached(shown.max(reached)) == Flow::Cancel {
            cancel.cancel();
        }
    }
}
