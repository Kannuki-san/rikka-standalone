use core::ptr;

pub(crate) unsafe fn unlink<T>(
    first: *mut *mut T,
    gone: *mut T,
    next_of: impl Fn(*mut T) -> *mut *mut T,
) -> bool {
    let mut place = first;
    unsafe {
        while !(*place).is_null() && !ptr::eq(*place, gone) {
            place = next_of(*place);
        }
        let is_there = !(*place).is_null();
        if is_there {
            place.write(next_of(gone).read());
        }
        is_there
    }
}

#[derive(Debug)]
#[repr(C)]
pub(crate) struct ListEntry {
    pub(crate) next: *mut ListEntry,
    pub(crate) previous: *mut ListEntry,
}

impl ListEntry {
    pub(crate) const NONE: Self = Self {
        next: ptr::null_mut(),
        previous: ptr::null_mut(),
    };

    pub(crate) unsafe fn begin(head: *mut Self) {
        unsafe {
            head.write(Self {
                next: head,
                previous: head,
            });
        }
    }

    pub(crate) unsafe fn is_empty(head: *const Self) -> bool {
        unsafe { ptr::eq((*head).next, head) }
    }

    pub(crate) unsafe fn iterate(head: *mut Self) -> impl Iterator<Item = *mut Self> + Clone {
        let mut at = unsafe { (*head).next };
        core::iter::from_fn(move || {
            let found = (!ptr::eq(at, head)).then_some(at)?;
            at = unsafe { (*found).next };
            Some(found)
        })
    }

    pub(crate) unsafe fn insert_before(place: *mut Self, entry: *mut Self) {
        unsafe {
            let previous = (*place).previous;
            entry.write(Self {
                next: place,
                previous,
            });
            (*previous).next = entry;
            (*place).previous = entry;
        }
    }

    pub(crate) unsafe fn remove(entry: *mut Self) {
        unsafe {
            let Self { next, previous } = entry.read();
            (*previous).next = next;
            (*next).previous = previous;
            Self::begin(entry);
        }
    }
}
