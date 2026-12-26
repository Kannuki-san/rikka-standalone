use rikka_nt_abi::{NtStatus, Plain};
use rikka_nt_kernel::subsystem::{Protect, User, allocate};
use rikka_nt_shared::Mutex;

static FREE: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Memory of the program for what its methods are given and answer.
#[derive(Debug)]
pub struct Scratch(u64);

impl Scratch {
    /// How much there is.
    pub const LEN: usize = 0x1000;

    /// Takes a block.
    ///
    /// # Errors
    ///
    /// Fails when there is no memory.
    pub fn new() -> Result<Self, NtStatus> {
        const BLOCKS: usize = 16;
        if let Some(block) = FREE.lock().pop() {
            return Ok(Self(block));
        }
        let blocks = allocate(BLOCKS * Self::LEN, Protect::READ_WRITE)?;
        let mut blocks = blocks.step_by(Self::LEN).map(|block| block as u64);
        let first = blocks.next().ok_or(NtStatus::NO_MEMORY)?;
        FREE.lock().extend(blocks);
        Ok(Self(first))
    }

    /// Where value `index` of `T` is.
    #[must_use]
    pub fn slot<T: Plain>(&self, index: usize) -> User<T> {
        User::new(self.0).at(index)
    }

    /// Puts bytes at its beginning, cut to what fits, and returns where.
    ///
    /// # Errors
    ///
    /// Fails when the program took the memory away.
    pub fn put(&self, bytes: &[u8]) -> Result<u64, NtStatus> {
        User::new(self.0).write_all(&bytes[..bytes.len().min(Self::LEN)])?;
        Ok(self.0)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        FREE.lock().push(self.0);
    }
}
