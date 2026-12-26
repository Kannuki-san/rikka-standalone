use std::sync::OnceLock;

use rikka_nt_shared::Private;

const PAGE_LEN: usize = 256;

type Page<T> = Box<[OnceLock<T>; PAGE_LEN]>;

#[derive(Debug)]
pub(super) struct Pages<T>(OnceLock<Box<[OnceLock<Page<T>>; PAGE_LEN]>>);

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self(OnceLock::new())
    }
}

fn blank<T>() -> Box<[OnceLock<T>; PAGE_LEN]> {
    Box::new([const { OnceLock::new() }; PAGE_LEN])
}

impl<T> Pages<T> {
    pub(super) fn get(&self, number: u16, make: impl FnOnce() -> T) -> &T {
        let [low, high] = number.to_le_bytes().map(usize::from);
        let known = self.0.get().and_then(|pages| pages[high].get());
        if let Some(known) = known.and_then(|page| page[low].get()) {
            return known;
        }
        let _private = Private::enter();
        let pages = self.0.get_or_init(blank);
        pages[high].get_or_init(blank)[low].get_or_init(make)
    }
}
