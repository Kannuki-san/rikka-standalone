use std::sync::Arc;

use ade_tools::{ChangeSet, Jobs};

use crate::answer::Answer;
use crate::thread::Thread;

#[derive(Debug, Default)]
pub(crate) struct LateChanges(Vec<(u64, ChangeSet)>);

impl LateChanges {
    pub(crate) fn gather(&mut self, jobs: &Jobs) {
        self.0.extend(jobs.take_changes());
    }

    pub(crate) fn place(
        &mut self,
        mut answer: Option<&mut Answer>,
        thread: &mut Arc<Thread>,
    ) -> bool {
        let is_answering = answer.is_some();
        let mut placed = false;
        self.0.retain(|(command, changes)| {
            let is_answered = answer
                .as_deref_mut()
                .is_some_and(|answer| answer.place_changes(*command, changes));
            let is_settled = !is_answered && thread.awaits(*command);
            if is_settled {
                Arc::make_mut(thread).place_changes(*command, changes);
            }
            placed |= is_answered || is_settled;
            is_answering && !is_answered && !is_settled
        });
        placed
    }
}
