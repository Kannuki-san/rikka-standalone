/// Why a shader could not be translated.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("bytecode ends early")]
    Truncated,
    #[error("unknown kind of shader {0}")]
    UnknownStage(u32),
    #[error("unknown operation {0}")]
    UnknownOperation(u32),
    #[error("operation {0} is not supported")]
    Unsupported(String),
    #[error("operand {0} is not supported")]
    UnsupportedOperand(String),
    #[error("{0} is not declared")]
    Undeclared(String),
    #[error("{0} is damaged")]
    Damaged(&'static str),
    #[error("control flow does not nest")]
    ControlFlow,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
