use std::collections::HashSet;

use ade_thread::Call;
use ade_tools::{Inspection, ToolAction};
use rikka_ui::{Label, tr};

use crate::call_summary::CallSummary;
use crate::file_change::{ChangedLines, FileChange};

const BETWEEN: &str = " · ";

/// What a call counts as in the line that sums up a run of calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallKind {
    Read,
    Search,
    List,
    Edit,
    Command,
    Picture,
    WebSearch,
    WebPage,
    Computer,
    Job,
    Agent,
    Skill,
    Named(String),
}

impl CallKind {
    #[must_use]
    pub fn of(action: &ToolAction<'_>, name: &str) -> CallKind {
        match action {
            ToolAction::Command { .. } => CallKind::Command,
            ToolAction::Inspect { look, .. } => match look.inspection() {
                Inspection::Read => CallKind::Read,
                Inspection::Search => CallKind::Search,
                Inspection::List => CallKind::List,
            },
            ToolAction::Write { .. } | ToolAction::Edit { .. } => CallKind::Edit,
            ToolAction::View { .. } => CallKind::Picture,
            ToolAction::Search { .. } => CallKind::WebSearch,
            ToolAction::Fetch { .. } => CallKind::WebPage,
            ToolAction::Operate(_) => CallKind::Computer,
            ToolAction::Job { .. } => CallKind::Job,
            ToolAction::Ask { .. }
            | ToolAction::Action { .. }
            | ToolAction::Tool { .. }
            | ToolAction::Unknown => CallKind::Named(name.to_owned()),
        }
    }

    fn counted(&self, count: usize) -> Label {
        let count = count as i64;
        match self {
            CallKind::Read => tr!("chat.calls.read", count = count),
            CallKind::Search => tr!("chat.calls.search", count = count),
            CallKind::List => tr!("chat.calls.list", count = count),
            CallKind::Edit => tr!("chat.calls.edit", count = count),
            CallKind::Command => tr!("chat.calls.command", count = count),
            CallKind::Picture => tr!("chat.calls.picture", count = count),
            CallKind::WebSearch => tr!("chat.calls.web-search", count = count),
            CallKind::WebPage => tr!("chat.calls.web-page", count = count),
            CallKind::Computer => tr!("chat.calls.computer", count = count),
            CallKind::Job => tr!("chat.calls.job", count = count),
            CallKind::Agent => tr!("chat.calls.agent", count = count),
            CallKind::Skill => tr!("chat.calls.skill", count = count),
            CallKind::Named(name) => {
                tr!("chat.calls.named", name = name.as_str(), count = count)
            }
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Tally<'a> {
    counts: Vec<(CallKind, usize)>,
    files: HashSet<&'a str>,
    lines: ChangedLines,
    failed: usize,
}

impl<'a> Tally<'a> {
    pub(crate) fn add(&mut self, call: &'a Call, summary: &CallSummary<'a>) {
        let change = FileChange::of(call, &summary.action);
        match (&change, &summary.action) {
            (Some(FileChange::Made(change)), _) => self.count_files([change.path.as_str()], 0),
            (_, ToolAction::Write { path, .. } | ToolAction::Edit { path }) => {
                self.count_files([*path], 0);
            }
            _ => self.count(&summary.kind, 1),
        }
        if let Some(FileChange::Ran(changes)) = &change {
            let paths = changes.files.iter().map(|file| file.path.as_str());
            self.count_files(paths, changes.unlisted.files);
        }
        if let Some(change) = &change {
            let lines = change.lines();
            self.lines.added += lines.added;
            self.lines.removed += lines.removed;
        }
        self.failed += usize::from(call.is_failed());
    }

    fn count_files(&mut self, paths: impl IntoIterator<Item = &'a str>, unlisted: usize) {
        let fresh = paths
            .into_iter()
            .filter(|path| self.files.insert(path))
            .count();
        self.count(&CallKind::Edit, fresh + unlisted);
    }

    fn count(&mut self, kind: &CallKind, more: usize) {
        if more == 0 {
            return;
        }
        match self.counts.iter_mut().find(|(counted, _)| counted == kind) {
            Some((_, count)) => *count += more,
            None => self.counts.push((kind.clone(), more)),
        }
    }

    pub(crate) fn upto_edits(&self) -> String {
        joined(&self.counts[..self.edits_end()])
    }

    pub(crate) fn past_edits(&self) -> Option<String> {
        let rest = &self.counts[self.edits_end()..];
        (!rest.is_empty()).then(|| format!("{}{}", BETWEEN.trim_start(), joined(rest)))
    }

    pub(crate) fn lines(&self) -> ChangedLines {
        self.lines
    }

    fn edits_end(&self) -> usize {
        self.counts
            .iter()
            .position(|(kind, _)| *kind == CallKind::Edit)
            .map_or(self.counts.len(), |at| at + 1)
    }

    pub(crate) fn failures(&self) -> Option<Label> {
        (self.failed > 0).then(|| tr!("chat.calls.failed", count = self.failed as i64))
    }
}

fn joined(counts: &[(CallKind, usize)]) -> String {
    counts
        .iter()
        .map(|(kind, count)| kind.counted(*count).to_string())
        .collect::<Vec<_>>()
        .join(BETWEEN)
}
