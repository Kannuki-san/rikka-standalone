use std::path::PathBuf;

use ade_picture_tools::{HistoryOrder, Order, Rect, Request};
use rikka_image_edit::Picture;

/// How the picture the agent works on stands.
#[derive(Clone, Debug)]
pub struct Shown {
    pub name: String,
    pub picture: Picture,
    /// Its working file, or the name that one will ask for.
    pub file: PathBuf,
    /// Whether the file is there already.
    pub is_written: bool,
    /// Why the file does not hold the picture as it stands, when it does not.
    pub unwritten: Option<String>,
    /// Where the last change shows, when it left the rest as it was.
    pub changed: Option<Rect>,
}

/// What the agent does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Work {
    Reading,
    Looking,
    Measuring,
    /// By the name the change will have.
    Editing(String),
    Travelling,
    Beginning(String),
    Opening(PathBuf),
    Saving(PathBuf),
    Closing,
}

/// Something that happens in the workshop, for whoever watches.
#[derive(Clone, Debug)]
pub enum Activity {
    Begins(Work),
    /// This picture stands this way from now on.
    Stands(Shown),
    /// The agent looks at this part of the shown picture.
    Looks(Rect),
    /// No picture is open any more.
    Empties,
    /// The order is carried out, or refused.
    Ends {
        is_refused: bool,
    },
}

impl Work {
    pub(crate) fn of(order: &Order) -> Work {
        match &order.request {
            Request::Document | Request::Fonts(_) | Request::History(HistoryOrder::List) => {
                Work::Reading
            }
            Request::View(_) => Work::Looking,
            Request::Measure(_) => Work::Measuring,
            Request::Edit(edit) => Work::Editing(edit.name.clone()),
            Request::Material(order) => Work::Editing(order.name.clone()),
            Request::History(_) => Work::Travelling,
            Request::New(new) => Work::Beginning(new.name.clone()),
            Request::Open(path) => Work::Opening(path.clone()),
            Request::Save(saving) => Work::Saving(saving.path.clone()),
            Request::Close => Work::Closing,
        }
    }
}
