use std::path::Path;

use ade_git::RepoState;
use ade_thread::Desk;
use rikka_app::prelude::*;

use crate::project::act::dispose;
use crate::project::realm::Realm;
use crate::project::runner::Runner;
use crate::project::workspace::Workspace;

use super::Project;

const RECENT_WORKTREES: usize = 3;

impl Project {
    pub(in crate::project) fn release_idle(&mut self) {
        self.release_threads();
        self.release_workspaces();
    }

    fn release_threads(&mut self) {
        let Self {
            threads,
            runners,
            open,
            store,
            cut_short,
            ..
        } = self;
        let Some(store) = store.as_ref() else {
            return;
        };
        let threads = threads.release_unless(|id| id == open.as_str());
        let desks: Vec<Desk> = runners
            .release_unless(|id, runner| {
                id == open.as_str() || !runner.is_idle() || cut_short.contains(id)
            })
            .into_iter()
            .map(Runner::into_desk)
            .collect();
        for desk in &desks {
            store.release(desk.thread().id());
        }
        if !threads.is_empty() || !desks.is_empty() {
            dispose((threads, desks));
        }
    }

    pub(super) fn release_workspaces(&mut self) {
        let shown = self.shown_root();
        let recent = match self.realm {
            Realm::Chat => 0,
            Realm::Project => RECENT_WORKTREES,
        };
        let Self {
            workspaces,
            visited,
            runners,
            root: home,
            ..
        } = self;
        visited.retain(|root| *root != shown && workspaces.contains_key(root));
        if shown != *home {
            visited.insert(0, shown.clone());
        }
        visited.truncate(recent);

        let is_released = |root: &Path, workspace: &Workspace| {
            let is_needed = root == home.as_path()
                || root == shown
                || runners.iter().any(|(_, runner)| runner.root() == root);
            let is_kept = match root.is_dir() {
                true => visited.iter().any(|recent| recent == root) || workspace.holds_work(),
                false => workspace.is_busy(),
            };
            !is_needed && !is_kept
        };
        if !workspaces
            .iter()
            .any(|(root, workspace)| is_released(root, workspace))
        {
            return;
        }
        workspaces
            .extract_if(.., |root, workspace| is_released(root, workspace))
            .for_each(|(_, workspace)| workspace.close());
    }

    pub(in crate::project) fn surveyed(&mut self, root: &Path, read: Result<RepoState, String>) {
        let Some(workspace) = self.workspace(root) else {
            skip_view();
            return;
        };
        workspace.surveyed(read);
        if root == self.root {
            self.release_workspaces();
        }
    }
}
