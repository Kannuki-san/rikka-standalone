use std::path::{Path, PathBuf};
use std::sync::Arc;

use ade_video_tools::{HistoryOrder, Order};
use rikka_gpu::ComputedFrame;
use rikka_video_project::Project;

/// How the project stands.
#[derive(Clone, Debug)]
pub struct Shown {
    pub name: String,
    pub project: Arc<Project>,
    /// Its working file, or the name that one will ask for.
    pub file: PathBuf,
    /// Whether the file is there already.
    pub is_written: bool,
    /// Why the file does not hold the project as it stands, when it does not.
    pub unwritten: Option<String>,
    /// Where the playhead belongs now.
    pub frame: i64,
    /// Frames the last change is best seen at.
    pub changed: Vec<i64>,
}

/// What the agent does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Work {
    Reading,
    Studying(PathBuf),
    Listening,
    Looking,
    /// By the name the change will have.
    Editing(String),
    Showing,
    Travelling,
    Beginning(String),
    Opening(PathBuf),
    Saving(PathBuf),
    Exporting,
}

/// Something that happens in the workshop, for whoever watches.
#[derive(Clone, Debug)]
pub enum Activity {
    Begins(Work),
    /// The project stands this way from now on.
    Stands(Shown),
    /// The agent turns to these frames of the program.
    Looks(Vec<i64>),
    /// The agent wants a moment shown, playing or not when it says so.
    Presents {
        frame: i64,
        plays: Option<bool>,
    },
    /// This many of all frames are written, the last of them looking like this.
    Renders {
        done: u64,
        total: u64,
        frame: Option<ComputedFrame>,
    },
    /// The order is carried out, or refused.
    Ends {
        is_refused: bool,
    },
}

impl Work {
    pub(crate) fn of(order: &Order) -> Work {
        let studied = |media: &ade_video_tools::MediaRef| match media {
            ade_video_tools::MediaRef::Path(path) => Work::Studying(path.clone()),
            ade_video_tools::MediaRef::Id(_) => Work::Looking,
        };
        match order {
            Order::Project(_) | Order::Fonts(_) | Order::History(HistoryOrder::List(_)) => {
                Work::Reading
            }
            Order::Media(paths) => match paths.as_slice() {
                [only] => Work::Studying(only.clone()),
                _ => Work::Reading,
            },
            Order::Shots(order) => studied(&order.media),
            Order::Listen(_) => Work::Listening,
            Order::View(_) => Work::Looking,
            Order::Edit(order) => Work::Editing(order.name.clone()),
            Order::Show(_) => Work::Showing,
            Order::History(_) => Work::Travelling,
            Order::New(order) => Work::Beginning(order.name.clone()),
            Order::Open(order) => Work::Opening(order.path.clone()),
            Order::Save(order) => Work::Saving(order.path.clone()),
            Order::Subtitles(order) => Work::Saving(Path::to_path_buf(&order.path)),
            Order::Export(_) => Work::Exporting,
        }
    }
}
