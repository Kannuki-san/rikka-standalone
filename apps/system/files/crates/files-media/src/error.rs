#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Drive(#[from] files_drives::Error),
    #[error("failed to read the image: {0}")]
    Read(String),
    #[error("failed to write to the drive: {0}")]
    Write(String),
    #[error("failed to read the drive: {0}")]
    ReadBack(String),
    #[error("failed to write the backup: {0}")]
    Output(String),
    #[error("image of {image} bytes does not fit a {capacity}-byte drive")]
    TooLarge { image: u64, capacity: u64 },
    #[error("verification failed at byte {offset}")]
    Mismatch { offset: u64 },
    #[error("verification failed for {name}")]
    FileMismatch { name: String },
    #[error("image has no UEFI boot loader")]
    NoBootLoader,
    #[error("{name} is larger than FAT32 allows")]
    TooLargeForFat32 { name: String },
    #[error("{name} cannot be split: {reason}")]
    Unsplittable { name: String, reason: String },
    #[error("malformed WIM: {0}")]
    Wim(String),
    #[error("cancelled")]
    Cancelled,
    #[error("failed to start the job: {0}")]
    Start(String),
}

impl From<rikka_wim::Error> for Error {
    fn from(error: rikka_wim::Error) -> Error {
        match error {
            rikka_wim::Error::Read(error) => Error::Read(error.to_string()),
            rikka_wim::Error::Write(error) => Error::Write(error.to_string()),
            error => Error::Wim(error.to_string()),
        }
    }
}
