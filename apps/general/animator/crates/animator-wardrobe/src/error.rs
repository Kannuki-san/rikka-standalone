#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("an outfit entry names nothing")]
    Unnamed,
    #[error("duplicate outfit key of {name} at frame {frame}")]
    Repeated { name: String, frame: u32 },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
