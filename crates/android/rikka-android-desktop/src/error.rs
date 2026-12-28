use std::io;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the desktop is gone")]
    Gone,
    #[error("no wayland compositor answers")]
    Wayland(#[from] rikka_wayland::Error),
    #[error("graphics device is not usable")]
    Device(#[from] io::Error),
    #[error("compositor names no graphics device")]
    NoDevice,
    #[error("compositor takes no buffers of format {0:#010x}")]
    Format(u32),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
