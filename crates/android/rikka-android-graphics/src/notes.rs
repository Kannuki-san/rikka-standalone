use rikka_android_gralloc::NOTES_LEN;

const DATASPACE: usize = 0;
const BLEND_MODE: usize = 1;

/// What programs note about a buffer for whoever has it next, in memory all of
/// them share.
#[derive(Debug)]
pub(crate) struct Notes(*mut i32);

impl Notes {
    pub(crate) fn map(file: i32) -> Option<Self> {
        let memory = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                NOTES_LEN,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file,
                0,
            )
        };
        (memory != libc::MAP_FAILED).then(|| Self(memory.cast()))
    }

    fn get(&self, at: usize) -> i32 {
        unsafe { self.0.add(at).read_volatile() }
    }

    fn set(&self, at: usize, value: i32) {
        unsafe { self.0.add(at).write_volatile(value) };
    }

    pub(crate) fn dataspace(&self) -> i32 {
        self.get(DATASPACE)
    }

    pub(crate) fn set_dataspace(&self, value: i32) {
        self.set(DATASPACE, value);
    }

    pub(crate) fn blend_mode(&self) -> i32 {
        self.get(BLEND_MODE)
    }

    pub(crate) fn set_blend_mode(&self, value: i32) {
        self.set(BLEND_MODE, value);
    }
}

impl Drop for Notes {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.0.cast(), NOTES_LEN) };
    }
}
