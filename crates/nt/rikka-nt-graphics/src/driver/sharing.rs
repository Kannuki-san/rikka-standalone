use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::User;

use super::fields::{Fields, Mailbox, Record, read_table};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Description {
    pub(crate) dimension: u32,
    pub(crate) usage: u32,
    pub(crate) bind: u32,
    pub(crate) map: u32,
    pub(crate) misc: u32,
    pub(crate) format: u32,
    pub(crate) samples: u32,
    pub(crate) sample_quality: u32,
    pub(crate) level_count: u32,
    pub(crate) layer_count: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) depth: u32,
}

const WORDS: usize = 13;
const DATA_LEN: usize = WORDS * size_of::<u32>();

impl Description {
    fn words(&self) -> [u32; WORDS] {
        [
            self.dimension,
            self.usage,
            self.bind,
            self.map,
            self.misc,
            self.format,
            self.samples,
            self.sample_quality,
            self.level_count,
            self.layer_count,
            self.width,
            self.height,
            self.depth,
        ]
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        self.words()
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect()
    }

    pub(super) fn read(at: u64, len: u32) -> Result<Self, NtStatus> {
        if (len as usize) < DATA_LEN {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let [
            dimension,
            usage,
            bind,
            map,
            misc,
            format,
            samples,
            sample_quality,
            level_count,
            layer_count,
            width,
            height,
            depth,
        ] = Fields::new(at).words::<WORDS>()?;
        Ok(Self {
            dimension,
            usage,
            bind,
            map,
            misc,
            format,
            samples,
            sample_quality,
            level_count,
            layer_count,
            width,
            height,
            depth,
        })
    }
}

#[derive(Debug)]
pub(super) struct Allocator {
    device: u64,
    allocate: u64,
    free: u64,
    mailbox: Mailbox,
}

impl Allocator {
    pub(super) fn new(device: u64, callbacks: u64, first: usize) -> Result<Self, NtStatus> {
        Ok(Self {
            device,
            allocate: read_table(callbacks, first)?,
            free: read_table(callbacks, first + 1)?,
            mailbox: Mailbox::new()?,
        })
    }

    pub(super) fn tell(&self, description: &Description, runtime: u64) -> Result<u32, NtStatus> {
        const DATA_AT: u64 = 0x200;
        const ALLOCATION_AT: u64 = 0x400;
        const ALLOCATION_LEN: usize = 0x100;
        let request = |page: u64| {
            let record = Record::default()
                .pointer(page + DATA_AT)
                .word(DATA_LEN as u32)
                .pointer(runtime)
                .word(0)
                .word(1)
                .pointer(page + ALLOCATION_AT);
            let record = description
                .words()
                .into_iter()
                .fold(record.up_to(DATA_AT as usize), Record::word);
            record.up_to(ALLOCATION_AT as usize).zeros(ALLOCATION_LEN)
        };
        self.mailbox
            .exchange(self.allocate, self.device, request, |page| {
                User::new(page + ALLOCATION_AT).read()
            })
    }

    pub(super) fn forget(&self, runtime: u64) {
        let request = Record::default()
            .pointer(runtime)
            .word(0)
            .pointer(0)
            .word(0);
        if let Err(status) = self.mailbox.send(self.free, self.device, &request) {
            tracing::warn!(%status, "failed to give up memory");
        }
    }
}
