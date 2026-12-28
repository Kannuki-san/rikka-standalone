use rikka_android_gralloc::{Description, FILE_COUNT, NUMBER_COUNT};

/// A `native_handle_t` of Android, with as many files and numbers as our
/// buffers have.
#[repr(C)]
#[derive(Debug)]
pub(crate) struct Handle {
    version: i32,
    file_count: i32,
    number_count: i32,
    pub(crate) files: [i32; FILE_COUNT],
    numbers: [i32; NUMBER_COUNT],
}

const VERSION: i32 = 12;

impl Handle {
    /// The handle at an address, if one of our buffers is there.
    pub(crate) unsafe fn at<'a>(address: *const Self) -> Option<&'a Self> {
        let handle = unsafe { address.as_ref() }?;
        let is_ours = handle.version == VERSION
            && handle.file_count == FILE_COUNT as i32
            && handle.number_count == NUMBER_COUNT as i32;
        is_ours.then_some(handle)
    }

    pub(crate) fn description(&self) -> Option<Description> {
        Description::read(&self.numbers)
    }

    /// A copy with files of its own.
    pub(crate) fn duplicate(&self) -> Option<Box<Self>> {
        let files = self
            .files
            .map(|file| unsafe { libc::fcntl(file, libc::F_DUPFD_CLOEXEC, 0) });
        let copy = Box::new(Self {
            version: self.version,
            file_count: self.file_count,
            number_count: self.number_count,
            files,
            numbers: self.numbers,
        });
        files.iter().all(|file| *file >= 0).then_some(copy)
    }

    pub(crate) fn close(self: Box<Self>) {
        for file in self.files {
            unsafe { libc::close(file) };
        }
    }
}
