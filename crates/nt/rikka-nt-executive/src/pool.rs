use core::ptr::{self, NonNull};

const PAGE_LEN: usize = 0x1000;
const HEADER_LEN: usize = 16;

/// What the address of every block is a multiple of.
pub const BLOCK_ALIGNMENT: usize = 16;

const CLASS_LENS: [usize; 20] = [
    32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 512, 672, 816, 1008, 1360, 2032,
    4080,
];
const LARGEST_BLOCK: usize = CLASS_LENS[CLASS_LENS.len() - 1] - HEADER_LEN;

const IN_USE: u32 = 0x5573_6564;
const FREED: u32 = 0x4672_6565;

/// The four letters a driver marks its memory with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct Tag(pub u32);

/// Where a pool gets whole pages from.
///
/// # Safety
///
/// Pages handed out must be writable, start at a multiple of the length of a
/// page and belong to the pool until it gives them back.
pub unsafe trait PageSource {
    fn take(&mut self, pages: usize) -> Option<NonNull<u8>>;

    /// Takes pages back that were handed out at once, and tells how many they
    /// were, or nothing when they were not.
    fn give_back(&mut self, first: NonNull<u8>) -> Option<usize>;
}

#[repr(C)]
struct Header {
    tag: Tag,
    state: u32,
    class: u32,
    reserved: u32,
}

struct Free {
    next: *mut Free,
}

/// Memory in blocks of any length. A block as long as a page or longer starts
/// at the beginning of one, as drivers expect.
#[derive(Debug)]
pub struct Pool<S> {
    source: S,
    free: [*mut Free; CLASS_LENS.len()],
}

unsafe impl<S: Send> Send for Pool<S> {}

fn class_for(len: usize) -> Option<usize> {
    let needed = len + HEADER_LEN;
    (len <= LARGEST_BLOCK)
        .then(|| CLASS_LENS.iter().position(|&class| class >= needed))
        .flatten()
}

fn header_of(block: NonNull<u8>) -> *mut Header {
    unsafe { block.as_ptr().sub(HEADER_LEN).cast() }
}

impl<S: PageSource> Pool<S> {
    pub const fn new(source: S) -> Self {
        Self {
            source,
            free: [ptr::null_mut(); CLASS_LENS.len()],
        }
    }

    pub fn source(&mut self) -> &mut S {
        &mut self.source
    }

    fn refill(&mut self, class: usize) -> Option<()> {
        const OFFSET: usize = PAGE_LEN - HEADER_LEN;
        let len = CLASS_LENS[class];
        let page = self.source.take(1)?;
        let count = (OFFSET + HEADER_LEN) / len;
        for index in (0..count).rev() {
            unsafe {
                let header = page.as_ptr().add(index * len).cast::<Header>();
                header.write(Header {
                    tag: Tag::default(),
                    state: FREED,
                    class: class as u32,
                    reserved: 0,
                });
                let block = header.add(1).cast::<Free>();
                block.write(Free {
                    next: self.free[class],
                });
                self.free[class] = block;
            }
        }
        Some(())
    }

    /// Takes a block, whose contents are whatever was there.
    pub fn take(&mut self, len: usize, tag: Tag) -> Option<NonNull<u8>> {
        let Some(class) = class_for(len) else {
            return self.source.take(len.div_ceil(PAGE_LEN));
        };
        if self.free[class].is_null() {
            self.refill(class)?;
        }
        let block = NonNull::new(self.free[class])?;
        unsafe {
            self.free[class] = block.read().next;
            let header = header_of(block.cast());
            (*header).tag = tag;
            (*header).state = IN_USE;
        }
        Some(block.cast())
    }

    /// Gives a block back, or tells that it is none or was given back already.
    ///
    /// # Safety
    ///
    /// The address must be readable, and nobody may use the block any more.
    pub unsafe fn give_back(&mut self, block: NonNull<u8>) -> bool {
        let address = block.as_ptr() as usize;
        if address.is_multiple_of(PAGE_LEN) {
            return self.source.give_back(block).is_some();
        }
        if !address.is_multiple_of(BLOCK_ALIGNMENT) {
            return false;
        }
        let header = header_of(block);
        unsafe {
            let class = (*header).class as usize;
            if (*header).state != IN_USE || class >= CLASS_LENS.len() {
                return false;
            }
            (*header).state = FREED;
            block.cast::<Free>().write(Free {
                next: self.free[class],
            });
            self.free[class] = block.as_ptr().cast();
        }
        true
    }
}
