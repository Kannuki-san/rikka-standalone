use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use ade_git::Repo;
use rikka_sync::Mutex;

use crate::tree::Tree;

const STORE: &str = "rikka-ade/changes";

static TREES: LazyLock<Mutex<BTreeMap<PathBuf, Arc<Tree>>>> = LazyLock::new(Mutex::default);

pub(crate) fn store() -> Option<PathBuf> {
    Some(rikka_dirs::cache_home()?.join(STORE))
}

pub(crate) fn reached(folder: &Path, command: &str) -> Vec<(Arc<Tree>, Option<Repo>)> {
    let Ok(origin) = Repo::discover(folder) else {
        let is_everything = folder.parent().is_none() || rikka_dirs::home() == Some(folder);
        return match is_everything {
            true => Vec::new(),
            false => vec![(tree(folder), None)],
        };
    };
    let named: Vec<Repo> = origin
        .checkouts()
        .into_iter()
        .filter(|root| root != origin.root() && names(command, folder, root))
        .filter_map(|root| Repo::discover(&root).ok())
        .collect();
    std::iter::once(origin)
        .chain(named)
        .map(|repo| (tree(repo.root()), Some(repo)))
        .collect()
}

fn tree(root: &Path) -> Arc<Tree> {
    let mut trees = TREES.lock();
    if let Some(known) = trees.get(root) {
        return Arc::clone(known);
    }
    trees.retain(|root, _| root.is_dir());
    let fresh = Arc::new(Tree::new(root.to_owned()));
    trees.insert(root.to_owned(), Arc::clone(&fresh));
    fresh
}

fn names(command: &str, folder: &Path, root: &Path) -> bool {
    let is_named = |path: &Path, before: &str| {
        let Some(path) = path.to_str().filter(|path| !path.is_empty()) else {
            return false;
        };
        let written = format!("{before}{path}");
        command.match_indices(&written).any(|(at, _)| {
            command[at + written.len()..]
                .chars()
                .next()
                .is_none_or(|next| !(next.is_alphanumeric() || matches!(next, '-' | '_' | '.')))
        })
    };
    let from_home = || {
        let inside = root.strip_prefix(rikka_dirs::home()?).ok()?;
        Some(
            ["~/", "$HOME/", "${HOME}/"]
                .iter()
                .any(|home| is_named(inside, home)),
        )
    };
    is_named(root, "")
        || root
            .strip_prefix(folder)
            .is_ok_and(|inside| is_named(inside, ""))
        || from_home().unwrap_or(false)
}

/// Does `act`, which writes to `path`, without taking what it writes for the work of a command
/// that runs at the same time.
pub fn apart_from_commands<T>(path: &Path, act: impl FnOnce() -> T) -> T {
    let path = path
        .ancestors()
        .find_map(|existing| existing.canonicalize().ok());
    let tree = path.and_then(|path| {
        TREES
            .lock()
            .values()
            .filter(|tree| path.starts_with(tree.root()))
            .max_by_key(|tree| tree.root().components().count())
            .cloned()
    });
    apart(tree.as_slice(), act)
}

/// Does `act` like [`apart_from_commands`], when it may write to any working tree.
pub fn apart_from_all_commands<T>(act: impl FnOnce() -> T) -> T {
    let trees: Vec<Arc<Tree>> = TREES.lock().values().cloned().collect();
    apart(&trees, act)
}

fn apart<T>(trees: &[Arc<Tree>], act: impl FnOnce() -> T) -> T {
    let mut watched: Vec<_> = trees
        .iter()
        .map(|tree| tree.lock())
        .filter(|state| state.is_watched())
        .collect();
    for state in &mut watched {
        state.observe(None);
    }
    let done = act();
    for state in &mut watched {
        state.overlook();
    }
    done
}
