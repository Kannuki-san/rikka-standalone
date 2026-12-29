use std::io;
use std::time::Duration;

/// How samples come, which are always 32 bit floats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
}

/// Plays what it is given.
pub trait Player: Send {
    /// Takes samples, and comes back when it is time for the next ones.
    fn play(&mut self, samples: &[f32]) -> io::Result<()>;

    /// How long it takes until the last samples are heard.
    fn latency(&self) -> Duration;
}

/// Hears what is said.
pub trait Recorder: Send {
    /// Waits for samples until there are as many as asked for.
    fn record(&mut self, samples: &mut [f32]) -> io::Result<()>;

    /// How old samples are when they come.
    fn latency(&self) -> Duration;
}

/// Where sound goes to and comes from.
pub trait Sound: Send + Sync + 'static {
    fn player(&self, format: Format) -> io::Result<Box<dyn Player>>;

    fn recorder(&self, format: Format) -> io::Result<Box<dyn Recorder>>;
}
