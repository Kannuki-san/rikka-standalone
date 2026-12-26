use std::sync::OnceLock;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use rikka_nt_kernel::subsystem::Argument;
use rikka_sync::Mutex;

const CHUNK_LEN: usize = 4096;
const CHUNKS: usize = 4096;
const STEP: u32 = 4;

type Chunk = [AtomicPtr<()>; CHUNK_LEN];

static TABLE: [OnceLock<Box<Chunk>>; CHUNKS] = [const { OnceLock::new() }; CHUNKS];
static FREE: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static NEXT: AtomicU32 = AtomicU32::new(1);

fn cell(number: u32) -> Option<&'static AtomicPtr<()>> {
    let index = number as usize;
    let chunk = TABLE.get(index / CHUNK_LEN)?;
    let chunk = chunk.get_or_init(|| Box::new([const { AtomicPtr::new(std::ptr::null_mut()) }; _]));
    Some(&chunk[index % CHUNK_LEN])
}

pub(super) fn keep<T>(object: Box<T>) -> u64 {
    let number = FREE
        .lock()
        .pop()
        .unwrap_or_else(|| NEXT.fetch_add(1, Ordering::Relaxed));
    let Some(cell) = cell(number) else {
        tracing::error!("too many objects of the driver");
        return 0;
    };
    cell.store(Box::into_raw(object).cast(), Ordering::Release);
    (number * STEP).into()
}

pub(super) struct Handle<T: 'static> {
    raw: u64,
    object: Option<&'static T>,
}

impl<T> Clone for Handle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Handle<T> {}

impl<T> Argument for Handle<T> {
    fn from_raw(raw: u64) -> Self {
        Self {
            raw,
            object: find(raw),
        }
    }
}

impl<T> Handle<T> {
    pub(super) fn get(self) -> Option<&'static T> {
        self.object
    }

    pub(super) fn take(self) -> Option<Box<T>> {
        let number = (self.raw / u64::from(STEP)) as u32;
        let object = cell(number)?.swap(std::ptr::null_mut(), Ordering::AcqRel);
        if object.is_null() {
            return None;
        }
        FREE.lock().push(number);
        Some(unsafe { Box::from_raw(object.cast()) })
    }
}

pub(super) fn find<T>(raw: u64) -> Option<&'static T> {
    let number = u32::try_from(raw).ok()? / STEP;
    let object = cell(number)?.load(Ordering::Acquire).cast::<T>();
    unsafe { object.as_ref() }
}
