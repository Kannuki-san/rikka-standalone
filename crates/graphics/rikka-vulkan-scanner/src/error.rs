#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the registry is not well-formed XML: {0}")]
    Xml(#[from] rikka_xml::Error),
    #[error("<{element}> has no {attribute}")]
    Lacks {
        element: String,
        attribute: &'static str,
    },
    #[error("{0:?} is not a number")]
    Number(String),
    #[error("{0:?} is not a valid dependency")]
    Dependency(String),
    #[error("the registry knows no {0}")]
    Unknown(String),
    #[error("{first} and {second} would both be named {name}")]
    Clash {
        name: String,
        first: String,
        second: String,
    },
    #[error("{command}: {reason}")]
    Command {
        command: String,
        reason: &'static str,
    },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
