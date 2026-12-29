use std::path::Path;
use std::sync::Arc;

use ade_git::Difference;
use rikka_file_edit::History;

use crate::segment::Segment;
use crate::tracking::Standing;

#[derive(Debug)]
pub(crate) struct Command {
    pub(crate) id: u64,
    pub(crate) text: Arc<str>,
    pub(crate) standing: Standing,
    pub(crate) history: Option<History>,
    pub(crate) checkpoint: u64,
    pub(crate) segments: Vec<Segment>,
    pub(crate) lost: bool,
}

impl Command {
    pub(crate) fn new(
        id: u64,
        text: Arc<str>,
        standing: Standing,
        history: Option<&History>,
    ) -> Command {
        Command {
            id,
            text,
            standing,
            history: history.cloned(),
            checkpoint: history.map_or(0, History::checkpoint),
            segments: Vec::new(),
            lost: false,
        }
    }

    fn names(&self, difference: &Difference) -> bool {
        let is_named = |path: &Path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| self.text.contains(name))
        };
        is_named(&difference.path) || difference.from.as_deref().is_some_and(is_named)
    }
}

pub(crate) fn author(
    running: &[Command],
    ending: Option<u64>,
    difference: &Difference,
) -> Option<usize> {
    running
        .iter()
        .enumerate()
        .max_by_key(|(at, command)| {
            (
                command.names(difference),
                command.standing == Standing::Awaited,
                Some(command.id) == ending,
                *at,
            )
        })
        .map(|(at, _)| at)
}
