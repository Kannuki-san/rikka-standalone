use core::cell::UnsafeCell;
use core::ops::Range;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use rikka_nt_executive::Tag;

use crate::driver::UnicodeString;
use crate::{memory, time};

#[repr(C)]
struct Gone {
    name: UnicodeString,
    start: u64,
    end: u64,
    time: u64,
}

const MOST: usize = 50;

struct List(UnsafeCell<[Gone; MOST]>);

unsafe impl Sync for List {}

static LIST: List = List(UnsafeCell::new(unsafe {
    core::mem::MaybeUninit::zeroed().assume_init()
}));
static POINTER: AtomicPtr<Gone> = AtomicPtr::new(LIST.0.get().cast());
static LAST: AtomicU32 = AtomicU32::new(0);

pub(crate) fn places() -> (*const u8, *const u8) {
    let pointer = (&raw const POINTER).cast();
    (pointer, LAST.as_ptr().cast_const().cast())
}

pub(crate) unsafe fn remember(module: &UnicodeString, range: Range<u64>) {
    const TAG: Tag = Tag(u32::from_le_bytes(*b"MmDT"));
    let index = match LAST.load(Ordering::Acquire) as usize {
        MOST.. => 0,
        index => index,
    };
    unsafe {
        let place = LIST.0.get().cast::<Gone>().add(index);
        if let Some(before) = NonNull::new((*place).name.letters.cast()) {
            memory::give_back(before);
        }
        let &UnicodeString { len, room, letters } = module;
        let copy = memory::take(room.into(), TAG);
        let copy = copy.map_or(ptr::null_mut(), |copy| copy.as_ptr().cast::<u16>());
        if !copy.is_null() {
            ptr::copy_nonoverlapping(letters, copy, usize::from(room / 2));
        }
        let (len, room) = if copy.is_null() { (0, 0) } else { (len, room) };
        place.write(Gone {
            name: UnicodeString {
                len,
                room,
                letters: copy,
            },
            start: range.start,
            end: range.end,
            time: time::system_time(),
        });
    }
    LAST.store(index as u32 + 1, Ordering::Release);
}
