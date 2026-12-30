#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Warning {
    #[error("missing resource \"{uri}\": {reason}")]
    MissingResource { uri: String, reason: String },

    #[error("{0}")]
    Unsupported(String),

    #[error("{0}")]
    Repaired(String),

    #[error("further warnings are left out")]
    LeftOut,
}

impl Warning {
    pub(crate) fn bytes(&self) -> usize {
        let text = match self {
            Self::MissingResource { uri, reason } => uri.len() + reason.len(),
            Self::Unsupported(text) | Self::Repaired(text) => text.len(),
            Self::LeftOut => 0,
        };
        size_of::<Self>() + text
    }
}
