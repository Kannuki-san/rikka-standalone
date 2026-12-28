mod error;
mod info;
mod store;
mod trash;

pub use error::{Error, Result};
pub use trash::{
    TrashEntry, can_trash, ensure_home, entries, erase, folders, holds, is_top_level, restore,
    trash,
};
