use rikka_app::prelude::*;

use crate::occupancy::Edits;
use crate::project;
use crate::workbench::{FrameId, ProjectId, Workbench, within};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Leaving {
    Asking,
    Saving,
}

impl Workbench {
    pub(crate) fn ask_to_leave(&mut self, frame: FrameId) {
        match self.unsaved_behind(frame).is_empty() {
            true => self.leave(frame),
            false => {
                self.leaving.insert(frame, Leaving::Asking);
            }
        }
    }

    pub(crate) fn leaving(&self, frame: FrameId) -> Option<Leaving> {
        self.leaving.get(&frame).copied()
    }

    pub(crate) fn unsaved_names(&self, frame: FrameId) -> String {
        self.unsaved_behind(frame)
            .into_iter()
            .filter_map(|id| self.project(id))
            .map(|project| project::name_of(project.root()))
            .collect::<Vec<String>>()
            .join(", ")
    }

    pub(crate) fn answer_leaving(&mut self, frame: FrameId, answer: Unsaved) {
        let unsaved = self.unsaved_behind(frame);
        match answer {
            Unsaved::Cancel => {
                self.leaving.remove(&frame);
            }
            Unsaved::Discard => {
                for id in unsaved {
                    within(id, |project, _| project.discard_edits());
                }
                self.leave(frame);
            }
            Unsaved::Save if unsaved.is_empty() => self.leave(frame),
            Unsaved::Save => {
                self.leaving.insert(frame, Leaving::Saving);
                for id in unsaved {
                    within(id, |project, _| project.save_edits());
                }
            }
        }
    }

    pub(crate) fn edits_settled(&mut self) {
        let saving: Vec<FrameId> = self
            .leaving
            .iter()
            .filter(|(_, leaving)| **leaving == Leaving::Saving)
            .map(|(frame, _)| *frame)
            .collect();
        if saving.is_empty() {
            return skip_view();
        }
        for frame in saving {
            let unsaved = self.unsaved_behind(frame);
            if unsaved.is_empty() {
                self.leave(frame);
            } else if unsaved
                .iter()
                .all(|id| self.roster.edits_of(*id) == Edits::Unsaved)
            {
                self.leaving.remove(&frame);
            }
        }
    }

    fn unsaved_behind(&self, frame: FrameId) -> Vec<ProjectId> {
        let shown = self.roster.frame(frame).and_then(|frame| frame.shown());
        let is_last = self.roster.is_last_visible(frame);
        self.core
            .projects
            .ids()
            .into_iter()
            .filter(|id| is_last || shown == Some(*id))
            .filter(|id| self.roster.edits_of(*id) != Edits::Saved)
            .collect()
    }

    fn leave(&mut self, frame: FrameId) {
        self.leaving.remove(&frame);
        self.hide(frame);
        self.roster.tuck_away(frame);
    }
}
