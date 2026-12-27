use std::alloc::{Layout, alloc, dealloc};
use std::collections::HashMap;
use std::ptr::NonNull;

use rikka_nt_executive::{BLOCK_ALIGNMENT, PageSource, Pool, Tag};

const PAGE: usize = 0x1000;
const TAG: Tag = Tag(u32::from_le_bytes(*b"Test"));

#[derive(Default)]
struct Pages {
    lent: HashMap<NonNull<u8>, usize>,
    limit: Option<usize>,
}

fn layout(pages: usize) -> Layout {
    Layout::from_size_align(pages * PAGE, PAGE).unwrap()
}

unsafe impl PageSource for Pages {
    fn take(&mut self, pages: usize) -> Option<NonNull<u8>> {
        if self.limit.is_some_and(|limit| self.lent.len() >= limit) {
            return None;
        }
        let made = NonNull::new(unsafe { alloc(layout(pages)) })?;
        self.lent.insert(made, pages);
        Some(made)
    }

    fn give_back(&mut self, first: NonNull<u8>) -> Option<usize> {
        let pages = self.lent.remove(&first)?;
        unsafe { dealloc(first.as_ptr(), layout(pages)) };
        Some(pages)
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        for (first, pages) in self.lent.drain() {
            unsafe { dealloc(first.as_ptr(), layout(pages)) };
        }
    }
}

#[test]
fn blocks_never_overlap_and_are_aligned() {
    let mut pool = Pool::new(Pages::default());
    let lens = [
        0, 1, 15, 16, 17, 100, 500, 1000, 2016, 2017, 4064, 4065, 4096, 9000,
    ];
    let mut blocks = Vec::new();
    for round in 0..40 {
        for (index, &len) in lens.iter().enumerate() {
            let block = pool.take(len, TAG).unwrap();
            let address = block.as_ptr() as usize;
            assert!(address.is_multiple_of(BLOCK_ALIGNMENT));
            assert!(len < PAGE || address.is_multiple_of(PAGE), "{len}");
            let mark = (round * lens.len() + index) as u8;
            unsafe { block.as_ptr().write_bytes(mark, len) };
            blocks.push((block, len, mark));
        }
        if round % 3 == 0 {
            let (block, ..) = blocks.swap_remove(round * 5 % blocks.len());
            assert!(unsafe { pool.give_back(block) });
        }
    }
    for (block, len, mark) in blocks {
        let bytes = unsafe { std::slice::from_raw_parts(block.as_ptr(), len) };
        assert!(bytes.iter().all(|&byte| byte == mark), "{len}");
        assert!(unsafe { pool.give_back(block) });
    }
}

#[test]
fn blocks_given_back_twice_are_noticed() {
    let mut pool = Pool::new(Pages::default());
    let (small, large) = (pool.take(40, TAG).unwrap(), pool.take(PAGE, TAG).unwrap());
    let inside = unsafe { small.add(8) };
    assert!(!unsafe { pool.give_back(inside) });
    assert!(unsafe { pool.give_back(small) });
    assert!(!unsafe { pool.give_back(small) });
    assert!(unsafe { pool.give_back(large) });
    assert!(!unsafe { pool.give_back(large) });
}

#[test]
fn memory_that_is_used_up_is_told() {
    let mut pool = Pool::new(Pages {
        lent: HashMap::new(),
        limit: Some(1),
    });
    let taken = std::iter::from_fn(|| pool.take(2000, TAG)).count();
    assert_eq!(taken, 2);
    assert!(pool.take(PAGE, TAG).is_none());
}
