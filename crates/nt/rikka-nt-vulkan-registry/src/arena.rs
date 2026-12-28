use std::cell::Cell;

const WORD_LEN: usize = size_of::<u64>();
const BLOCK_WORDS: usize = 2048;

#[derive(Debug, Default)]
pub(crate) struct Arena {
    blocks: Vec<Box<[u64]>>,
    used: usize,
}

thread_local! {
    static KEPT: Cell<Option<Arena>> = const { Cell::new(None) };
}

impl Arena {
    pub(crate) fn take() -> Self {
        KEPT.take().unwrap_or_default()
    }

    pub(crate) fn put_back(mut self) {
        self.blocks.truncate(1);
        self.used = 0;
        KEPT.set(Some(self));
    }

    pub(crate) fn allocate(&mut self, len: usize) -> usize {
        let count = len.div_ceil(WORD_LEN);
        let used = self.used;
        if self
            .blocks
            .last()
            .is_none_or(|block| block.len() - used < count)
        {
            self.blocks
                .push(vec![0; count.max(BLOCK_WORDS)].into_boxed_slice());
            self.used = 0;
        }
        let index = self.blocks.len() - 1;
        let words = &mut self.blocks[index][self.used..self.used + count];
        words.fill(0);
        self.used += count;
        words.as_mut_ptr() as usize
    }
}
