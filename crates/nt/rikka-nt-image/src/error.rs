/// Why bytes are not an image this crate can lay out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("image has no executable signature")]
    Signature,
    #[error("image ends early")]
    Truncated,
    #[error("image has unsupported machine {0:#06x}")]
    Machine(u16),
    #[error("image has unsupported optional header {0:#06x}")]
    OptionalHeader(u16),
    #[error("image has invalid alignment")]
    Alignment,
    #[error("image has section outside its size")]
    SectionBounds,
    #[error("image has unsupported relocation type {0}")]
    Relocation(u8),
    #[error("image has no relocations")]
    Fixed,
    #[error("image has no room for another export")]
    Exports,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
