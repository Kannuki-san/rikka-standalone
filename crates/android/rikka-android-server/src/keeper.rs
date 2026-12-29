use std::io;

/// A program to start as a user of its own.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Start {
    pub user: u32,
    pub groups: Vec<u32>,
    pub program: String,
    pub arguments: Vec<String>,
}

/// Does what takes the rights of Android's administrator, which the services
/// themselves do not have.
pub trait Keeper: std::fmt::Debug + Send + Sync + 'static {
    /// Starts a program, and returns its process.
    fn start(&self, start: Start) -> io::Result<i32>;

    /// Makes a folder that belongs to a user, with all folders around it. The
    /// path is one of Android's.
    fn make_folder(&self, path: &str, user: u32, mode: u32) -> io::Result<()>;

    /// Removes a folder with everything in it. The path is one of Android's.
    fn remove_folder(&self, path: &str) -> io::Result<()>;

    /// Ends a process at once.
    fn kill(&self, process: i32) -> io::Result<()>;
}
