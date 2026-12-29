use std::fs;
use std::path::Path;

use rikka_tool::Reply;

use crate::Told;

/// Makes the folder a file is to be written into.
pub fn make_room(path: &Path) -> Told<()> {
    match path.parent() {
        Some(folder) => fs::create_dir_all(folder)
            .map_err(|error| format!("failed to make {}: {error}", folder.display())),
        None => Ok(()),
    }
}

/// Makes the folder of a file that is to be written, and refuses to lose one that is there.
pub fn replaceable(path: &Path, overwrite: bool) -> Told<()> {
    if path.exists() && !overwrite {
        return Err(format!(
            "{} exists already; pass `overwrite` if the person wants it replaced",
            path.display()
        ));
    }
    make_room(path)
}

/// Tells what happened outside the workshop before the reply or refusal itself.
pub fn with_news(news: Option<&str>, reply: Told<Reply>) -> Told<Reply> {
    match news {
        Some(news) => reply
            .map(|reply| reply.prefaced(&format!("{news}\n")))
            .map_err(|refusal| format!("{news}\n{refusal}")),
        None => reply,
    }
}
