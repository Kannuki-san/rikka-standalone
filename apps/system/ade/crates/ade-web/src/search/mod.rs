mod brave;
mod key;
mod query;

pub(crate) use brave::Brave;
pub use key::SearchKey;
pub use query::{Freshness, Query};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub title: String,
    pub address: String,
    pub published: Option<String>,
    pub excerpt: String,
}

/// A picture on some page of the web.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundPicture {
    pub title: String,
    /// The page that shows it.
    pub page: String,
    /// The address of the picture itself.
    pub picture: String,
    /// The address of a small copy.
    pub thumbnail: String,
    /// Width and height, when known.
    pub size: Option<(u32, u32)>,
}
