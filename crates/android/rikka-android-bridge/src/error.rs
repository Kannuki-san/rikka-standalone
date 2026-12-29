use std::io;

/// Why libraries for ARM64 cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this processor lacks instructions translated programs need")]
    Processor,
    #[error("failed to read {0}")]
    Read(String, #[source] io::Error),
    #[error("{0} is no library for its machine")]
    Image(String, #[source] rikka_android_elf::Error),
    #[error("failed to map memory")]
    Memory(#[source] io::Error),
    #[error("failed to start a thread")]
    Thread(#[source] io::Error),
    #[error("the dynamic linker for arm64 has ended early")]
    Linker,
    #[error("library {0} has no function {1}")]
    Symbol(String, String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
