use ade_thread::{Call, ChangeSet, SideEffect};
use ade_tools::ToolAction;
use rikka_file_edit::Change;
use rikka_llm::Value;

use crate::chat::Labels;
use crate::diff;
use crate::prelude::*;

pub(crate) enum FileChange<'a> {
    Ran(&'a ChangeSet),
    Made(&'a Change),
    Written {
        path: &'a str,
        content: &'a str,
    },
    Proposed {
        path: &'a str,
        edits: Vec<Replacement<'a>>,
    },
}

pub(crate) struct Replacement<'a> {
    pub(crate) old: String,
    pub(crate) new: &'a str,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChangedLines {
    pub(crate) added: usize,
    pub(crate) removed: usize,
}

impl<'a> FileChange<'a> {
    pub(crate) fn of(call: &'a Call, action: &ToolAction<'a>) -> Option<FileChange<'a>> {
        if let Some(changes) = call.detail().and_then(SideEffect::command_changes) {
            return Some(FileChange::Ran(changes));
        }
        if call.is_failed() {
            return None;
        }
        let made = call.detail().and_then(SideEffect::file_change);
        match (action, made) {
            (ToolAction::Edit { .. } | ToolAction::Write { .. }, Some(change)) => {
                Some(FileChange::Made(change))
            }
            (ToolAction::Write { path, content }, None) => {
                Some(FileChange::Written { path, content })
            }
            (ToolAction::Edit { path }, None) => Some(FileChange::Proposed {
                path,
                edits: proposed(call.input()),
            }),
            _ => None,
        }
    }

    pub(crate) fn lines(&self) -> ChangedLines {
        match self {
            FileChange::Ran(changes) => ChangedLines {
                added: changes.added(),
                removed: changes.removed(),
            },
            FileChange::Made(change) => ChangedLines {
                added: change.added,
                removed: change.removed,
            },
            FileChange::Written { content, .. } => ChangedLines {
                added: content.lines().count(),
                removed: 0,
            },
            FileChange::Proposed { edits, .. } => ChangedLines {
                added: edits.iter().map(|edit| edit.new.lines().count()).sum(),
                removed: edits.iter().map(|edit| edit.old.lines().count()).sum(),
            },
        }
    }

    pub(crate) fn view<C: Labels>(&self) -> Option<Element> {
        match self {
            FileChange::Ran(_) => None,
            FileChange::Made(change) => diff::changed::<C>(change),
            FileChange::Written { path, content } => diff::written::<C>(path, content),
            FileChange::Proposed { path, edits } => diff::replacing::<C>(path, edits),
        }
    }
}

fn proposed(input: &Value) -> Vec<Replacement<'_>> {
    input
        .get("edits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|edit| {
            let text = |field: &str| edit.get(field).and_then(Value::as_str);
            let old = match (text("old_string")?, text("old_string_end")) {
                (head, Some(end)) => format!("{head}\n…\n{end}"),
                (head, None) => head.to_owned(),
            };
            Some(Replacement {
                old,
                new: text("new_string").unwrap_or_default(),
            })
        })
        .collect()
}
