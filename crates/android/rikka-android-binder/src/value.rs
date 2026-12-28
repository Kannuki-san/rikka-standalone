use std::os::fd::{AsFd, OwnedFd};

use crate::error::{Error, Result};
use crate::object::Binder;
use crate::reader::Reader;
use crate::writer::Writer;

const PLAIN_TEXT: i32 = 1;

/// Something a method takes or returns.
pub trait Value: Sized {
    fn write(&self, parcel: &mut Writer);
    fn read(parcel: &mut Reader) -> Result<Self>;
}

/// Something lists and arrays consist of.
pub trait Element: Sized {
    fn write_element(&self, parcel: &mut Writer);
    fn read_element(parcel: &mut Reader) -> Result<Self>;
}

/// An object of Java or C++ that writes itself.
pub trait Parcelable: Sized {
    fn write(&self, parcel: &mut Writer);
    fn read(parcel: &mut Reader) -> Result<Self>;
}

/// An object as bytes, to be kept. It may hold neither files nor objects that
/// can be called.
pub fn to_bytes(value: &impl Parcelable) -> Result<Vec<u8>> {
    let mut parcel = Writer::new();
    value.write(&mut parcel);
    match parcel.objects.is_empty() {
        true => Ok(parcel.data),
        false => Err(Error::Parcel),
    }
}

/// Reads what [`to_bytes`] made.
pub fn from_bytes<T: Parcelable>(bytes: &[u8]) -> Result<T> {
    let mut parcel = Writer::new();
    parcel.raw(bytes);
    T::read(&mut Reader::from(parcel))
}

/// Something that may be missing.
pub trait Nullable: Sized {
    fn write_nullable(value: Option<&Self>, parcel: &mut Writer);
    fn read_nullable(parcel: &mut Reader) -> Result<Option<Self>>;
}

macro_rules! numbers {
    ($($kind:ty: $write:expr, $read:expr;)*) => {
        $(
            impl Value for $kind {
                fn write(&self, parcel: &mut Writer) {
                    let write: fn(&mut Writer, $kind) = $write;
                    write(parcel, *self);
                }

                fn read(parcel: &mut Reader) -> Result<Self> {
                    let read: fn(&mut Reader) -> Result<$kind> = $read;
                    read(parcel)
                }
            }

            impl Element for $kind {
                fn write_element(&self, parcel: &mut Writer) {
                    self.write(parcel);
                }

                fn read_element(parcel: &mut Reader) -> Result<Self> {
                    Self::read(parcel)
                }
            }
        )*
    };
}

numbers! {
    bool: Writer::bool, Reader::bool;
    i8: |parcel, value| parcel.i32(value.into()), |parcel| Ok(parcel.i32()? as i8);
    u16: |parcel, value| parcel.i32(value.into()), |parcel| Ok(parcel.i32()? as u16);
    i32: Writer::i32, Reader::i32;
    i64: Writer::i64, Reader::i64;
    f32: Writer::f32, Reader::f32;
    f64: Writer::f64, Reader::f64;
}

impl<T: Parcelable> Nullable for T {
    fn write_nullable(value: Option<&Self>, parcel: &mut Writer) {
        parcel.optional(value, |parcel, value| value.write(parcel));
    }

    fn read_nullable(parcel: &mut Reader) -> Result<Option<Self>> {
        parcel.optional(Self::read)
    }
}

impl Nullable for String {
    fn write_nullable(value: Option<&Self>, parcel: &mut Writer) {
        parcel.optional_string(value.map(String::as_str));
    }

    fn read_nullable(parcel: &mut Reader) -> Result<Option<Self>> {
        parcel.optional_string()
    }
}

impl Nullable for Binder {
    fn write_nullable(value: Option<&Self>, parcel: &mut Writer) {
        parcel.binder(value);
    }

    fn read_nullable(parcel: &mut Reader) -> Result<Option<Self>> {
        parcel.binder()
    }
}

impl Nullable for Vec<u8> {
    fn write_nullable(value: Option<&Self>, parcel: &mut Writer) {
        parcel.bytes(value.map(Vec::as_slice));
    }

    fn read_nullable(parcel: &mut Reader) -> Result<Option<Self>> {
        parcel.bytes()
    }
}

impl<T: Nullable> Value for Option<T> {
    fn write(&self, parcel: &mut Writer) {
        T::write_nullable(self.as_ref(), parcel);
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        T::read_nullable(parcel)
    }
}

impl<T: Nullable> Element for T {
    fn write_element(&self, parcel: &mut Writer) {
        T::write_nullable(Some(self), parcel);
    }

    fn read_element(parcel: &mut Reader) -> Result<Self> {
        T::read_nullable(parcel)?.ok_or(crate::Error::Parcel)
    }
}

impl<T: Element> Value for Vec<T> {
    fn write(&self, parcel: &mut Writer) {
        parcel.list(self, |parcel, element| element.write_element(parcel));
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        parcel.list(T::read_element)
    }
}

impl Value for OwnedFd {
    fn write(&self, parcel: &mut Writer) {
        parcel.file(self);
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        parcel.file()
    }
}

/// A `CharSequence` of Java without its styles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CharSequence(pub Option<String>);

fn skip_spans(parcel: &mut Reader) -> Result<()> {
    loop {
        let words = match parcel.i32()? {
            0 => return Ok(()),
            5 | 6 | 14 | 15 => 0,
            2 | 3 | 4 | 12 => 1,
            7 | 10 | 16 => 2,
            11 => {
                parcel.optional_string()?;
                0
            }
            18 => {
                parcel.optional_string()?;
                parcel.optional_string()?;
                0
            }
            _ => return Err(Error::Parcel),
        };
        let place = 3;
        parcel.raw((words + place) * 4)?;
    }
}

impl Parcelable for CharSequence {
    fn write(&self, parcel: &mut Writer) {
        parcel.i32(PLAIN_TEXT);
        parcel.string8(self.0.as_deref());
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let kind = parcel.i32()?;
        let text = parcel.string8()?;
        if kind != PLAIN_TEXT {
            skip_spans(parcel)?;
        }
        Ok(Self(text))
    }
}

/// A `ParcelFileDescriptor` of Java.
#[derive(Debug)]
pub struct ParcelFile(pub OwnedFd);

impl Clone for ParcelFile {
    fn clone(&self) -> Self {
        Self(
            self.0
                .try_clone()
                .expect("process has room for another file"),
        )
    }
}

impl Parcelable for ParcelFile {
    fn write(&self, parcel: &mut Writer) {
        parcel.i32(0);
        parcel.file(self.0.as_fd());
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let has_status = parcel.bool()?;
        let file = parcel.file()?;
        if has_status {
            drop(parcel.file()?);
        }
        Ok(Self(file))
    }
}
