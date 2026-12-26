#[derive(Clone, Copy, Debug)]
pub(crate) struct Fields<'a>(pub(crate) &'a [u8]);

impl<'a> Fields<'a> {
    pub(crate) fn array<const LEN: usize>(&self, at: usize) -> &'a [u8; LEN] {
        self.0[at..]
            .first_chunk()
            .expect("the structure is as long as its fields")
    }

    pub(crate) fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes(*self.array(at))
    }

    pub(crate) fn u32(&self, at: usize) -> u32 {
        u32::from_le_bytes(*self.array(at))
    }

    pub(crate) fn u64(&self, at: usize) -> u64 {
        u64::from_le_bytes(*self.array(at))
    }
}
