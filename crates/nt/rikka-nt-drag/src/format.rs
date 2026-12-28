use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{User, Width};

pub(crate) const MEMORY: u32 = 1;
pub(crate) const STREAM: u32 = 4;
pub(crate) const PICTURE: u32 = 16;

const CONTENT: u32 = 1;
const WHOLE: i32 = -1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Format {
    pub(crate) number: u32,
    pub(crate) aspect: u32,
    pub(crate) index: i32,
    pub(crate) media: u32,
}

fn offset() -> u64 {
    2 * pointer_len()
}

fn pointer_len() -> u64 {
    Width::of_process().slot(0, 1)
}

impl Format {
    pub(crate) fn new(number: u32, media: u32) -> Self {
        Self {
            number,
            aspect: CONTENT,
            index: WHOLE,
            media,
        }
    }

    pub(crate) fn len() -> u64 {
        match Width::of_process() {
            Width::Narrow => 20,
            Width::Wide => 32,
        }
    }

    pub(crate) fn read(at: u64) -> Result<Self, NtStatus> {
        let [aspect, index, media] = User::<[u32; 3]>::new(at + offset()).read()?;
        Ok(Self {
            number: User::<u16>::new(at).read()?.into(),
            aspect,
            index: index as i32,
            media,
        })
    }

    pub(crate) fn write(&self, at: u64) -> Result<(), NtStatus> {
        User::new(at).write_all(&self.bytes())
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![0; Self::len() as usize];
        bytes[..2].copy_from_slice(&(self.number as u16).to_le_bytes());
        let words = [self.aspect, self.index as u32, self.media];
        let start = offset() as usize;
        for (place, word) in bytes[start..].as_chunks_mut::<4>().0.iter_mut().zip(words) {
            place.copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }

    pub(crate) fn is_content(&self) -> bool {
        self.aspect == CONTENT
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Medium {
    pub(crate) kind: u32,
    pub(crate) handle: u64,
}

impl Medium {
    pub(crate) const LEN: usize = 24;

    pub(crate) fn read(at: u64) -> Result<Self, NtStatus> {
        Ok(Self {
            kind: User::new(at).read()?,
            handle: Width::of_process().read(at + pointer_len())?,
        })
    }

    pub(crate) fn write(&self, at: u64) -> Result<(), NtStatus> {
        let width = Width::of_process();
        User::new(at).write(self.kind)?;
        width.write(at + pointer_len(), self.handle)?;
        width.write(at + 2 * pointer_len(), 0)
    }
}
