/// Why the machine does not run.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// KVM is missing or refused something.
    #[error("failed to {action}: {source}")]
    Virtualization {
        action: &'static str,
        source: kvm_ioctls::Error,
    },
    #[error("KVM of this computer offers no timer by deadline")]
    NoTimer,
    #[error("failed to make memory: {0}")]
    Memory(#[from] rustix::io::Errno),
    #[error("memory of the machine is used up")]
    MemoryFull,
    #[error("kernel image is damaged: {0}")]
    Kernel(&'static str),
    /// The machine ended before it answered.
    #[error("machine has ended")]
    Ended,
    #[error("address {0:#x} is not in memory")]
    Address(u64),
    /// The processor met something it cannot go on from.
    #[error("processor stopped: {0}")]
    Processor(String),
}

/// What comes of using the machine.
pub type Result<T, E = Error> = std::result::Result<T, E>;

pub(crate) fn failed_to(action: &'static str) -> impl FnOnce(kvm_ioctls::Error) -> Error {
    move |source| Error::Virtualization { action, source }
}
