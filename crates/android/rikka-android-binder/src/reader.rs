use std::os::fd::{BorrowedFd, FromRawFd as _, OwnedFd, RawFd};
use std::sync::Arc;

use crate::connection::Shared;
use crate::driver::{FlatObject, TYPE_BINDER, TYPE_FD, TYPE_HANDLE};
use crate::error::{Error, Exception, Result};
use crate::object::{Binder, Local, Stability};
use crate::writer::Writer;

const REPLY_HEADER: i32 = -128;
const OBJECT_LEN: usize = size_of::<FlatObject>();

/// A parcel that is being read.
#[derive(Debug)]
pub struct Reader {
    contents: Contents,
    at: usize,
    ends_in_zeros: bool,
}

#[derive(Debug)]
enum Contents {
    Received {
        connection: Arc<Shared>,
        data: &'static [u8],
        objects: &'static [u64],
        taken: Vec<RawFd>,
    },
    Own {
        connection: Option<Arc<Shared>>,
        parcel: Writer,
    },
}

impl From<Writer> for Reader {
    fn from(parcel: Writer) -> Self {
        let connection = parcel.binders.iter().find_map(|binder| match binder {
            Binder::Remote(remote) => Some(remote.connection()),
            Binder::Local(_) => None,
        });
        Self::own(connection, parcel)
    }
}

impl Reader {
    pub(crate) unsafe fn received(
        connection: Arc<Shared>,
        data: &'static [u8],
        objects: &'static [u64],
    ) -> Self {
        Self {
            contents: Contents::Received {
                connection,
                data,
                objects,
                taken: Vec::new(),
            },
            at: 0,
            ends_in_zeros: false,
        }
    }

    /// A parcel that holds nothing.
    #[must_use]
    pub fn empty() -> Self {
        Self::own(None, Writer::new())
    }

    pub(crate) fn own(connection: Option<Arc<Shared>>, parcel: Writer) -> Self {
        Self {
            contents: Contents::Own { connection, parcel },
            at: 0,
            ends_in_zeros: false,
        }
    }

    fn data(&self) -> &[u8] {
        match &self.contents {
            Contents::Received { data, .. } => data,
            Contents::Own { parcel, .. } => &parcel.data,
        }
    }

    fn objects(&self) -> &[u64] {
        match &self.contents {
            Contents::Received { objects, .. } => objects,
            Contents::Own { parcel, .. } => &parcel.objects,
        }
    }

    /// Where the next value begins.
    pub fn position(&self) -> usize {
        self.at
    }

    /// Goes on reading somewhere else.
    pub fn seek(&mut self, position: usize) -> Result<()> {
        if position > self.data().len() {
            return Err(Error::Parcel);
        }
        self.at = position;
        Ok(())
    }

    /// How many bytes are left.
    pub fn remaining(&self) -> usize {
        self.data().len() - self.at
    }

    /// Reads numbers behind the end as zero from now on, as Java does:
    /// callers leave out arguments that were added after them.
    pub fn end_in_zeros(&mut self) {
        self.ends_in_zeros = true;
    }

    fn take<const LEN: usize>(&mut self) -> Result<[u8; LEN]> {
        if self.ends_in_zeros && self.remaining() == 0 {
            return Ok([0; LEN]);
        }
        let bytes = self.data()[self.at..].first_chunk().copied();
        let bytes = bytes.ok_or(Error::Parcel)?;
        self.at += LEN;
        Ok(bytes)
    }

    pub fn i32(&mut self) -> Result<i32> {
        self.take().map(i32::from_le_bytes)
    }

    pub fn u32(&mut self) -> Result<u32> {
        self.take().map(u32::from_le_bytes)
    }

    pub fn i64(&mut self) -> Result<i64> {
        self.take().map(i64::from_le_bytes)
    }

    pub fn u64(&mut self) -> Result<u64> {
        self.take().map(u64::from_le_bytes)
    }

    pub fn f32(&mut self) -> Result<f32> {
        self.take().map(f32::from_le_bytes)
    }

    pub fn f64(&mut self) -> Result<f64> {
        self.take().map(f64::from_le_bytes)
    }

    pub fn bool(&mut self) -> Result<bool> {
        self.i32().map(|value| value != 0)
    }

    /// Reads a length, which is negative when there is nothing.
    pub fn len(&mut self) -> Result<Option<usize>> {
        let len = self.i32()?;
        let Ok(len) = usize::try_from(len) else {
            return Ok(None);
        };
        if len > self.data().len() {
            return Err(Error::Parcel);
        }
        Ok(Some(len))
    }

    /// Reads bytes that were written as they are.
    pub fn raw(&mut self, len: usize) -> Result<&[u8]> {
        let start = self.at;
        let end = start.checked_add(len).ok_or(Error::Parcel)?;
        if end > self.data().len() {
            return Err(Error::Parcel);
        }
        self.at = end.next_multiple_of(4).min(self.data().len());
        Ok(&self.data()[start..end])
    }

    /// Reads a text in UTF-16 that may be missing.
    pub fn optional_string(&mut self) -> Result<Option<String>> {
        let Some(len) = self.len()? else {
            return Ok(None);
        };
        let bytes = self.raw((len + 1) * 2)?;
        let units = bytes[..len * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit));
        let text =
            char::decode_utf16(units).map(|part| part.unwrap_or(char::REPLACEMENT_CHARACTER));
        Ok(Some(text.collect()))
    }

    /// Reads a text in UTF-16.
    pub fn string(&mut self) -> Result<String> {
        self.optional_string()?.ok_or(Error::Parcel)
    }

    /// Reads a text in UTF-8 that may be missing.
    pub fn string8(&mut self) -> Result<Option<String>> {
        let Some(len) = self.len()? else {
            return Ok(None);
        };
        let bytes = self.raw(len + 1)?;
        Ok(Some(String::from_utf8_lossy(&bytes[..len]).into_owned()))
    }

    /// Reads an array of bytes that may be missing.
    pub fn bytes(&mut self) -> Result<Option<Vec<u8>>> {
        match self.len()? {
            Some(len) => self.raw(len).map(|bytes| Some(bytes.to_vec())),
            None => Ok(None),
        }
    }

    /// Reads a list, which is empty when it is missing.
    pub fn list<T>(&mut self, mut read: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let len = self.len()?.unwrap_or(0);
        (0..len).map(|_| read(self)).collect()
    }

    /// Reads a value that may be missing.
    pub fn optional<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<Option<T>> {
        match self.bool()? {
            true => read(self).map(Some),
            false => Ok(None),
        }
    }

    /// Reads a value that stands behind its length, and skips what `read`
    /// leaves of it. `read` learns where the value ends.
    pub fn sized<T>(&mut self, read: impl FnOnce(&mut Self, usize) -> Result<T>) -> Result<T> {
        let start = self.at;
        let len = usize::try_from(self.i32()?).map_err(|_| Error::Parcel)?;
        let end = start.checked_add(len).ok_or(Error::Parcel)?;
        let value = read(self, end)?;
        self.seek(end)?;
        Ok(value)
    }

    fn object(&mut self) -> Result<(FlatObject, bool)> {
        let start = self.at;
        let object = FlatObject {
            kind: self.u32()?,
            flags: self.u32()?,
            value: self.u64()?,
            cookie: self.u64()?,
        };
        debug_assert_eq!(self.at, start + OBJECT_LEN);
        Ok((object, self.objects().contains(&(start as u64))))
    }

    /// Reads an object that can be called.
    pub fn binder(&mut self) -> Result<Option<Binder>> {
        let (object, is_checked) = self.object()?;
        let stability = Stability::from_code(self.i32()?);
        if object.value == 0 && object.kind == TYPE_BINDER {
            return Ok(None);
        }
        if !is_checked {
            return Err(Error::Parcel);
        }
        match object.kind {
            TYPE_BINDER => {
                let local = unsafe { Local::from_address(object.value) };
                Ok(Some(Binder::Local(local)))
            }
            TYPE_HANDLE => {
                let connection = match &self.contents {
                    Contents::Received { connection, .. } => Some(connection),
                    Contents::Own { connection, .. } => connection.as_ref(),
                };
                let connection = connection.ok_or(Error::Parcel)?;
                let remote = connection.remote(object.value as u32, stability)?;
                Ok(Some(Binder::Remote(remote)))
            }
            _ => Err(Error::Parcel),
        }
    }

    /// Reads a file descriptor, which belongs to the caller from now on.
    pub fn file(&mut self) -> Result<OwnedFd> {
        let (object, is_checked) = self.object()?;
        if object.kind != TYPE_FD || !is_checked {
            return Err(Error::Parcel);
        }
        let descriptor = object.value as u32 as RawFd;
        match &mut self.contents {
            Contents::Received { taken, .. } if !taken.contains(&descriptor) => {
                taken.push(descriptor);
                Ok(unsafe { OwnedFd::from_raw_fd(descriptor) })
            }
            _ => {
                let file = unsafe { BorrowedFd::borrow_raw(descriptor) };
                Ok(file.try_clone_to_owned()?)
            }
        }
    }

    /// Copies `len` bytes with the objects in them, without knowing what they
    /// mean, so that they can be handed on.
    pub fn section(&mut self, len: usize) -> Result<Writer> {
        let start = self.at;
        let end = start.checked_add(len).ok_or(Error::Parcel)?;
        let mut offsets = self.objects().to_vec();
        offsets.retain(|offset| (start as u64..end as u64).contains(offset));
        offsets.sort_unstable();
        let mut section = Writer::new();
        let mut at = start;
        for offset in offsets {
            let offset = offset as usize;
            section
                .data
                .extend(self.data().get(at..offset).ok_or(Error::Parcel)?);
            self.at = offset;
            let kind = self.u32()?;
            self.at = offset;
            if kind == TYPE_FD {
                let descriptor = self.object()?.0.value as u32 as RawFd;
                section.file(unsafe { BorrowedFd::borrow_raw(descriptor) });
                at = self.at;
            } else {
                section.binder(self.binder()?.as_ref());
                at = self.at;
            }
        }
        section
            .data
            .extend(self.data().get(at..end).ok_or(Error::Parcel)?);
        self.at = end;
        Ok(section)
    }

    /// Reads which interface a call is meant for.
    pub fn interface(&mut self) -> Result<String> {
        let _violations = self.i32()?;
        let _work_source = self.i32()?;
        let _header = self.i32()?;
        self.string()
    }

    /// Reads how a call ended.
    pub fn status(&mut self) -> Result<()> {
        let code = self.i32()?;
        if code == 0 {
            return Ok(());
        }
        if code == REPLY_HEADER {
            let start = self.at;
            let len = usize::try_from(self.i32()?).map_err(|_| Error::Parcel)?;
            return self.seek(start + len);
        }
        let message = self.optional_string()?.unwrap_or_default();
        let trace = self.i32()?;
        if trace > 0 {
            let start = self.at - size_of::<i32>();
            self.seek(start + trace as usize)?;
        }
        let exception = Exception::from_code(code).unwrap_or(Exception::IllegalState);
        let code = match exception {
            Exception::ServiceSpecific => self.i32()?,
            _ => 0,
        };
        Err(Error::Exception {
            exception,
            code,
            message,
        })
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let Contents::Received {
            connection,
            data,
            objects,
            taken,
        } = &self.contents
        else {
            return;
        };
        for offset in *objects {
            let object = &data[*offset as usize..];
            let word = |at: usize| u32::from_le_bytes([0, 1, 2, 3].map(|byte| object[at + byte]));
            let descriptor = word(8) as RawFd;
            if word(0) == TYPE_FD && !taken.contains(&descriptor) {
                drop(unsafe { OwnedFd::from_raw_fd(descriptor) });
            }
        }
        connection.free(data.as_ptr() as u64);
    }
}
