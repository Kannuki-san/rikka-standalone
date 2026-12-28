use std::fs::File;
use std::io::{self, Read as _};
use std::os::fd::AsRawFd as _;
use std::path::Path;
use std::ptr;

use rikka_android_elf::{Image, Machine, Segment};

use crate::launch::Error;

pub(crate) const PAGE: u64 = 4096;
const HEADERS_LEN: u64 = PAGE;
const ALIGNMENT: usize = 2 << 20;

/// An image as the kernel would have laid it out.
#[derive(Debug)]
pub(crate) struct Mapped {
    pub(crate) image: Image,
    pub(crate) base: u64,
}

impl Mapped {
    pub(crate) fn load(path: &Path) -> Result<Self, Error> {
        let unreadable = |error| Error::Read(path.to_owned(), error);
        let file = File::open(path).map_err(unreadable)?;
        let mut headers = Vec::new();
        (&file)
            .take(HEADERS_LEN)
            .read_to_end(&mut headers)
            .map_err(unreadable)?;
        let image = Image::parse(&headers, Machine::X86_64).map_err(|error| Error::Image(path.to_owned(), error))?;
        let base = reserve((image.len() + PAGE) as usize).map_err(Error::Memory)?;
        for segment in &image.segments {
            map(&file, base, segment).map_err(Error::Memory)?;
        }
        Ok(Self { image, base })
    }

    pub(crate) fn spare_page(&self) -> u64 {
        self.base + self.image.len()
    }

    pub(crate) fn entry(&self) -> u64 {
        self.base + self.image.entry
    }
}

fn reserve(len: usize) -> io::Result<u64> {
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE;
    let whole = len + ALIGNMENT;
    let start = map_at(ptr::null_mut(), whole, libc::PROT_NONE, flags, None)?;
    let base = start.next_multiple_of(ALIGNMENT);
    unsafe {
        libc::munmap(start as *mut _, base - start);
        libc::munmap((base + len) as *mut _, start + whole - base - len);
    }
    Ok(base as u64)
}

fn map(file: &File, base: u64, segment: &Segment) -> io::Result<()> {
    let mut protection = 0;
    for (is_set, flag) in [
        (segment.is_readable, libc::PROT_READ),
        (segment.is_writable, libc::PROT_WRITE),
        (segment.is_executable, libc::PROT_EXEC),
    ] {
        protection |= if is_set { flag } else { 0 };
    }
    let fixed = libc::MAP_PRIVATE | libc::MAP_FIXED;
    let pages = segment.file_pages();
    if segment.file_len > 0 {
        let offset = segment.offset - (segment.address - pages.start);
        let at = (base + pages.start) as *mut u8;
        let len = (pages.end - pages.start) as usize;
        map_at(at, len, protection, fixed, Some((file, offset)))?;
        if segment.is_writable {
            let end = segment.address + segment.file_len;
            let rest = (pages.end - end) as usize;
            unsafe { ptr::write_bytes((base + end) as *mut u8, 0, rest) };
        }
    }
    let zeros = segment.zero_pages();
    if !zeros.is_empty() {
        let at = (base + zeros.start) as *mut u8;
        let len = (zeros.end - zeros.start) as usize;
        map_at(at, len, protection, fixed | libc::MAP_ANONYMOUS, None)?;
    }
    Ok(())
}

pub(crate) fn map_at(
    at: *mut u8,
    len: usize,
    protection: i32,
    flags: i32,
    file: Option<(&File, u64)>,
) -> io::Result<usize> {
    let (descriptor, offset) = match file {
        Some((file, offset)) => (file.as_raw_fd(), offset as libc::off_t),
        None => (-1, 0),
    };
    let start = unsafe { libc::mmap(at.cast(), len, protection, flags, descriptor, offset) };
    if start == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    Ok(start as usize)
}
