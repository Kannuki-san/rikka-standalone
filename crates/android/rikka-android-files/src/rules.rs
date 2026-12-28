use std::path::Path;

/// What an app wants to do with a file or a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    /// See that it is there, and how large it is.
    See,
    Read,
    /// Change, rename or remove it.
    Write,
    /// Make it, where nothing is yet.
    Create,
}

/// The package whose app made a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner(pub String);

/// The file or folder an app wants something of.
#[derive(Clone, Copy, Debug)]
pub struct Subject<'a> {
    /// Its place in the folder of the person.
    pub path: &'a Path,
    pub is_folder: bool,
    /// Nothing if no app made it.
    pub owner: Option<&'a Owner>,
}

/// Decides what apps may do with shared files.
pub trait Rules: Send + Sync + 'static {
    /// Whether a user may do something with a file.
    fn allow(&self, user: u32, subject: Subject<'_>, wish: Wish) -> bool;

    /// The package files belong to that a user makes.
    fn package_of(&self, user: u32) -> Option<Owner>;
}
