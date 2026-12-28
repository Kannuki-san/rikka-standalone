use std::time::Duration;

pub(crate) const COMMAND_LEN: usize = 8;
pub(crate) const REPLY_LEN: usize = 56;

pub(crate) const BAD_VALUE: i32 = -22;
pub(crate) const NOT_ENOUGH_DATA: i32 = -61;

/// What the sound server wants of a stream: the `StreamDescriptor.Command` of
/// Android as it lies in shared memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Exit,
    Status,
    Start,
    Burst(i32),
    Drain,
    Standby,
    Pause,
    Flush,
}

impl Command {
    /// What we tell ourselves to end a stream.
    pub(crate) const EXIT: [u8; COMMAND_LEN] = [0; COMMAND_LEN];

    pub(crate) fn read(bytes: &[u8; COMMAND_LEN]) -> Option<Self> {
        let [kind, value] = [0, 4].map(|at| {
            i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        });
        Some(match kind {
            0 => Self::Exit,
            1 => Self::Status,
            2 => Self::Start,
            3 => Self::Burst(value),
            4 => Self::Drain,
            5 => Self::Standby,
            6 => Self::Pause,
            7 => Self::Flush,
            _ => return None,
        })
    }
}

/// What a stream does between commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub(crate) enum State {
    Standby = 1,
    Idle = 2,
    Active = 3,
    Paused = 4,
}

impl State {
    /// The state after a command, if it may be given now.
    pub(crate) fn after(self, command: Command, is_input: bool) -> Option<Self> {
        use Command as Is;
        Some(match (self, command) {
            (state, Is::Status) => state,
            (Self::Standby, Is::Start) => Self::Idle,
            (Self::Paused, Is::Start) => Self::Active,
            (Self::Idle | Self::Active, Is::Burst(_)) => Self::Active,
            (Self::Paused, Is::Burst(_)) if !is_input => Self::Paused,
            (Self::Active, Is::Drain) if is_input => Self::Standby,
            (Self::Active | Self::Paused, Is::Drain) => Self::Idle,
            (Self::Active, Is::Pause) => Self::Paused,
            (Self::Paused, Is::Flush) if is_input => Self::Standby,
            (Self::Paused, Is::Flush) => Self::Idle,
            (Self::Idle, Is::Standby) => Self::Standby,
            _ => return None,
        })
    }
}

/// What a stream answers, as `StreamDescriptor.Reply` lies in shared memory.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Reply {
    pub(crate) status: i32,
    pub(crate) byte_count: i32,
    pub(crate) frames: i64,
    pub(crate) time: i64,
    pub(crate) latency: Duration,
    pub(crate) state: State,
}

impl Reply {
    pub(crate) fn write(&self) -> [u8; REPLY_LEN] {
        let mut bytes = [0; REPLY_LEN];
        let mut write = |at: usize, value: &[u8]| {
            bytes[at..at + value.len()].copy_from_slice(value);
        };
        write(0, &self.status.to_le_bytes());
        write(4, &self.byte_count.to_le_bytes());
        for at in [8, 24] {
            write(at, &self.frames.to_le_bytes());
            write(at + 8, &self.time.to_le_bytes());
        }
        write(40, &(self.latency.as_millis() as i32).to_le_bytes());
        write(48, &(self.state as i32).to_le_bytes());
        bytes
    }
}
