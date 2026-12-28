use std::io;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Damaged;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not a Windows image")]
    Foreign,
    #[error("unsupported Windows image: {0}")]
    Unsupported(&'static str),
    #[error("damaged Windows image: {0}")]
    Damaged(&'static str),
    #[error("failed to read the Windows image: {0}")]
    Read(#[source] io::Error),
    #[error("failed to write: {0}")]
    Write(#[source] io::Error),
    #[error("the Windows image has no image {0}")]
    NoImage(u32),
    #[error("cannot be split: {0}")]
    Unsplittable(&'static str),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
