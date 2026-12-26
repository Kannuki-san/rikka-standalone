/// What a file tells of the session it comes from: `TRACE_LOGFILE_HEADER`,
/// which is its first event.
#[derive(Clone, Debug)]
pub struct FileHeader<'a> {
    pub buffer_len: u32,
    pub build: u32,
    pub processors: u32,
    pub mode: u32,
    pub most_megabytes: u32,
    pub megahertz: u32,
    pub session: &'a str,
    pub path: &'a str,
    pub boot_time: u64,
    pub start_time: u64,
    /// How often a second the clock of the events counts.
    pub frequency: u64,
    /// Which clock that is.
    pub clock: u32,
}

const EVENT_HEAD_LEN: usize = 0x20;
const END_TIME_AT: usize = 0x10;
const BUFFERS_AT: usize = 0x24;
const FILE_HEADER_LEN: usize = 0x118;

impl FileHeader<'_> {
    /// Where the time the session ends and the number of buffers go in the
    /// first buffer, neither of which is known before.
    pub const LATER: [usize; 2] = [
        super::HEADER_LEN + EVENT_HEAD_LEN + END_TIME_AT,
        super::HEADER_LEN + EVENT_HEAD_LEN + BUFFERS_AT,
    ];

    /// The event itself, written at `time` by a process and one of its
    /// threads.
    #[must_use]
    pub fn event(&self, [process, thread]: [u32; 2], time: u64) -> Vec<u8> {
        const HEAD: [u8; 4] = [2, 0, 2, 0xc0];
        const VERSION: [u8; 4] = [10, 0, 1, 5];
        const TICKS_PER_BEAT: u32 = 156_250;
        const POINTER_LEN: u32 = 8;
        const PROVIDER_VERSION_AT: usize = 0x08;
        let texts: Vec<u8> = format!("{}\0{}\0", self.session, self.path)
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let len = EVENT_HEAD_LEN + FILE_HEADER_LEN + texts.len();
        let mut bytes = vec![0; EVENT_HEAD_LEN + FILE_HEADER_LEN];
        let mut put = |at: usize, field: &[u8]| bytes[at..at + field.len()].copy_from_slice(field);
        put(0, &HEAD);
        put(4, &(len as u16).to_le_bytes());
        put(8, &thread.to_le_bytes());
        put(12, &process.to_le_bytes());
        put(16, &time.to_le_bytes());
        let mut put = |at: usize, field: &[u8]| put(EVENT_HEAD_LEN + at, field);
        put(0, &self.buffer_len.to_le_bytes());
        put(4, &VERSION);
        for (at, value) in [
            (PROVIDER_VERSION_AT, self.build),
            (0x0c, self.processors),
            (0x18, TICKS_PER_BEAT),
            (0x1c, self.most_megabytes),
            (0x20, self.mode),
            (BUFFERS_AT, 1),
            (0x28, 1),
            (0x2c, POINTER_LEN),
            (0x34, self.megahertz),
            (0x110, self.clock),
        ] {
            put(at, &value.to_le_bytes());
        }
        for (at, value) in [
            (0xf8, self.boot_time),
            (0x100, self.frequency),
            (0x108, self.start_time),
        ] {
            put(at, &value.to_le_bytes());
        }
        bytes.extend(texts);
        bytes
    }
}
