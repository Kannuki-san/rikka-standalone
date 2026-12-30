mod entries;
mod search;
mod state;
mod view;

pub(crate) use search::search;
pub(crate) use state::{Library, Scope};
pub(super) use view::page;

use crate::project::state::Project;
use crate::project::tab::Tab;
use crate::workbench::{FrameId, Workbench};

pub(super) fn is_shown(workbench: &Workbench, frame: FrameId) -> bool {
    workbench.library(frame).is_some() && workbench.here().map(Project::tab) == Some(Tab::Threads)
}
