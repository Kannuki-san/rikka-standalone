#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Sound(#[from] rikka_audio::Error),

    #[error("failed to spawn thread `{name}`")]
    NoThread {
        name: &'static str,
        #[source]
        source: std::io::Error,
    },
}

impl Error {
    /// Whether the soundtrack itself could not be read, rather than this machine having no way to play it.
    #[must_use]
    pub fn is_unreadable(&self) -> bool {
        matches!(self, Error::Sound(rikka_audio::Error::Decode(_)))
    }
}
