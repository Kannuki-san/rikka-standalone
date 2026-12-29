use std::ops::Range;
use std::os::fd::{AsFd, AsRawFd as _, OwnedFd};
use std::sync::Arc;

use crate::driver::{FLAG_ACCEPTS_FDS, FlatObject, TYPE_BINDER, TYPE_FD, TYPE_HANDLE};
use crate::error::{Error, Exception};
use crate::object::{Binder, Stability};

const HEADER: i32 = i32::from_be_bytes(*b"SYST");
const NO_WORK_SOURCE: i32 = -1;
const GATHER_VIOLATIONS: i32 = i32::MIN;
const ALIGNMENT: usize = 4;

/// A parcel that is being filled.
#[derive(Clone, Debug, Default)]
pub struct Writer {
    pub(crate) data: Vec<u8>,
    pub(crate) objects: Vec<u64>,
    pub(crate) binders: Vec<Binder>,
    pub(crate) files: Vec<Arc<OwnedFd>>,
    shared: Vec<Range<usize>>,
    numbers_values: bool,
}

impl Writer {
    /// A parcel that holds nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A parcel for a call to an interface, which begins with its name.
    #[must_use]
    pub fn for_interface(descriptor: &str) -> Self {
        let mut parcel = Self::new();
        parcel.i32(GATHER_VIOLATIONS);
        parcel.i32(NO_WORK_SOURCE);
        parcel.i32(HEADER);
        parcel.string(descriptor);
        parcel
    }

    /// A parcel for a reader that remembers the texts and binders it has read, so
    /// that others may name them again.
    #[must_use]
    pub fn numbering_values() -> Self {
        Self {
            numbers_values: true,
            ..Self::default()
        }
    }

    fn mark_value(&mut self) {
        const NEW: i32 = -1;
        if self.numbers_values {
            self.i32(NEW);
        }
    }

    /// How many bytes the parcel has.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Whether nothing has been written.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn i32(&mut self, value: i32) {
        self.data.extend(value.to_le_bytes());
    }

    pub fn u32(&mut self, value: u32) {
        self.data.extend(value.to_le_bytes());
    }

    pub fn i64(&mut self, value: i64) {
        self.data.extend(value.to_le_bytes());
    }

    pub fn u64(&mut self, value: u64) {
        self.data.extend(value.to_le_bytes());
    }

    pub fn f32(&mut self, value: f32) {
        self.data.extend(value.to_le_bytes());
    }

    pub fn f64(&mut self, value: f64) {
        self.data.extend(value.to_le_bytes());
    }

    pub fn bool(&mut self, value: bool) {
        self.i32(value.into());
    }

    /// Writes a text in UTF-16, as Java and most native code do.
    pub fn string(&mut self, text: &str) {
        self.mark_value();
        let at = self.data.len();
        self.i32(0);
        let mut units = 0;
        for unit in text.encode_utf16() {
            self.data.extend(unit.to_le_bytes());
            units += 1;
        }
        self.data.extend([0; 2]);
        self.align();
        self.set_i32(at, units);
    }

    /// Writes a text that may be missing.
    pub fn optional_string(&mut self, text: Option<&str>) {
        match text {
            Some(text) => self.string(text),
            None => {
                self.mark_value();
                self.i32(-1);
            }
        }
    }

    /// Writes a text in UTF-8.
    pub fn string8(&mut self, text: Option<&str>) {
        self.mark_value();
        let Some(text) = text else {
            return self.i32(-1);
        };
        self.i32(text.len() as i32);
        self.data.extend(text.as_bytes());
        self.data.push(0);
        self.align();
    }

    /// Writes an array of bytes behind its length.
    pub fn bytes(&mut self, bytes: Option<&[u8]>) {
        match bytes {
            Some(bytes) => {
                self.i32(bytes.len() as i32);
                self.raw(bytes);
            }
            None => self.i32(-1),
        }
    }

    /// Writes bytes as they are, filled up to a whole word.
    pub fn raw(&mut self, bytes: &[u8]) {
        self.data.extend(bytes);
        self.align();
    }

    /// Writes a list behind its length.
    pub fn list<T>(
        &mut self,
        items: impl IntoIterator<Item = T, IntoIter: ExactSizeIterator>,
        mut write: impl FnMut(&mut Self, T),
    ) {
        let items = items.into_iter();
        self.i32(items.len() as i32);
        for item in items {
            write(self, item);
        }
    }

    /// Writes whether there is a value, and the value.
    pub fn optional<T>(&mut self, value: Option<T>, write: impl FnOnce(&mut Self, T)) {
        self.bool(value.is_some());
        if let Some(value) = value {
            write(self, value);
        }
    }

    /// Writes a value behind its length in bytes, which readers use to skip
    /// what they do not know.
    pub fn sized(&mut self, write: impl FnOnce(&mut Self)) {
        let at = self.data.len();
        self.i32(0);
        write(self);
        self.set_i32(at, (self.data.len() - at) as i32);
    }

    /// Writes a value without objects that readers find again: one that is like
    /// another before it takes no more room than a number.
    pub fn shared(&mut self, write: impl FnOnce(&mut Self)) {
        const NEW: i32 = 0;
        let at = self.data.len();
        self.i32(NEW);
        let start = self.data.len();
        write(self);
        let own = start..self.data.len();
        let bytes = &self.data[own.clone()];
        let known = self
            .shared
            .iter()
            .find(|known| self.data[(*known).clone()] == *bytes);
        match known.map(|known| start - known.start) {
            Some(back) => {
                self.data.truncate(at);
                self.i32(back as i32);
            }
            None => self.shared.push(own),
        }
    }

    /// Changes a number that was written at `at` before.
    pub fn set_i32(&mut self, at: usize, value: i32) {
        self.data[at..at + size_of::<i32>()].copy_from_slice(&value.to_le_bytes());
    }

    /// Writes an object that can be called.
    pub fn binder(&mut self, binder: Option<&Binder>) {
        self.mark_value();
        let object = match binder {
            None => FlatObject {
                kind: TYPE_BINDER,
                ..FlatObject::default()
            },
            Some(Binder::Local(local)) => {
                let address = local.address();
                FlatObject {
                    kind: TYPE_BINDER,
                    flags: FLAG_ACCEPTS_FDS,
                    value: address,
                    cookie: address,
                }
            }
            Some(Binder::Remote(remote)) => FlatObject {
                kind: TYPE_HANDLE,
                value: remote.handle().into(),
                ..FlatObject::default()
            },
        };
        self.object(&object, binder.is_some());
        let stability = binder.map_or(Stability::Undeclared, Binder::stability);
        self.i32(stability as i32);
        self.binders.extend(binder.cloned());
    }

    /// Writes a copy of a file descriptor. If the process has too many open to
    /// copy it, the parcel breaks and the call fails.
    pub fn file(&mut self, file: impl AsFd) {
        let Ok(file) = file.as_fd().try_clone_to_owned() else {
            tracing::error!("failed to copy file descriptor for parcel");
            return self.object(&FlatObject::default(), false);
        };
        self.object(
            &FlatObject {
                kind: TYPE_FD,
                flags: 0x17f | FLAG_ACCEPTS_FDS,
                value: file.as_raw_fd() as u64,
                cookie: 1,
            },
            true,
        );
        self.files.push(Arc::new(file));
    }

    /// Writes how a call ended: well, or with an exception.
    pub fn status(&mut self, error: Option<&Error>) {
        let Some(error) = error else {
            return self.i32(0);
        };
        let (exception, code, message) = match error {
            Error::Exception {
                exception,
                code,
                message,
            } => (*exception, *code, message.clone()),
            other => (Exception::IllegalState, 0, other.to_string()),
        };
        self.i32(exception as i32);
        self.string(&message);
        self.i32(0);
        match exception {
            Exception::ServiceSpecific => self.i32(code),
            Exception::Parcelable => self.i32(0),
            _ => {}
        }
    }

    /// Appends all of another parcel.
    pub fn append(&mut self, other: &Self) {
        let start = self.data.len() as u64;
        self.data.extend(&other.data);
        self.objects
            .extend(other.objects.iter().map(|offset| offset + start));
        self.binders.extend(other.binders.iter().cloned());
        self.files.extend(other.files.iter().cloned());
    }

    fn object(&mut self, object: &FlatObject, is_known_to_kernel: bool) {
        if is_known_to_kernel {
            self.objects.push(self.data.len() as u64);
        }
        self.u32(object.kind);
        self.u32(object.flags);
        self.u64(object.value);
        self.u64(object.cookie);
    }

    fn align(&mut self) {
        let len = self.data.len().next_multiple_of(ALIGNMENT);
        self.data.resize(len, 0);
    }
}
