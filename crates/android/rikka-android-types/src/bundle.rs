use std::sync::{Arc, OnceLock};

use rikka_android_binder::{Binder, Error, Parcelable, Reader, Result, Writer};

const MAGIC: i32 = 0x4c44_4e42;
const NATIVE_MAGIC: i32 = 0x4c44_4e44;

/// Named values that programs pass along. What came from another program is
/// kept as it is until somebody asks for a value.
#[derive(Clone, Debug)]
pub struct Bundle(Contents);

#[derive(Clone, Debug)]
enum Contents {
    Known(Vec<(String, Variant)>),
    Received {
        section: Writer,
        has_intent: bool,
        values: Arc<OnceLock<Vec<(String, Variant)>>>,
    },
}

/// A value of a bundle.
#[derive(Clone, Debug)]
pub enum Variant {
    Null,
    Text(String),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Bool(bool),
    Bytes(Vec<u8>),
    Texts(Vec<String>),
    Ints(Vec<i32>),
    Longs(Vec<i64>),
    Object(Option<Binder>),
    Bundle(Bundle),
    CharSequence(String),
    /// Objects of classes in a row.
    Parcelables(Vec<Variant>),
    /// An object of a class, laid out by it.
    Parcelable {
        class: String,
        contents: Writer,
    },
    /// A value this crate cannot take apart: its kind and what follows it.
    Other {
        kind: i32,
        contents: Writer,
    },
}

impl Default for Bundle {
    fn default() -> Self {
        Self(Contents::Known(Vec::new()))
    }
}

impl Bundle {
    /// A bundle without values.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a value to a bundle of this process.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, value: Variant) -> Self {
        if let Contents::Received { .. } = self.0 {
            self.0 = Contents::Known(self.values().unwrap_or_default().to_vec());
        }
        if let Contents::Known(values) = &mut self.0 {
            let name = name.into();
            values.retain(|(known, _)| *known != name);
            values.push((name, value));
        }
        self
    }

    /// Adds the values of another bundle, in place of those with the same names.
    #[must_use]
    pub fn with_all(self, other: &Self) -> Self {
        let added = other.values().unwrap_or_default().iter().cloned();
        added.fold(self, |bundle, (name, value)| bundle.with(name, value))
    }

    /// Whether the bundle has no values.
    pub fn is_empty(&self) -> bool {
        match &self.0 {
            Contents::Known(values) => values.is_empty(),
            Contents::Received { section, .. } => section.is_empty(),
        }
    }

    /// All values, as far as their kinds are known: a value whose length nobody
    /// can tell hides those behind it.
    pub fn values(&self) -> Result<&[(String, Variant)]> {
        let (section, values) = match &self.0 {
            Contents::Known(values) => return Ok(values),
            Contents::Received { section, .. } if section.is_empty() => return Ok(&[]),
            Contents::Received {
                section, values, ..
            } => (section, values),
        };
        if let Some(values) = values.get() {
            return Ok(values);
        }
        let mut parcel = Reader::from(section.clone());
        let count = parcel.len()?.unwrap_or(0);
        let read = (0..count)
            .map(|_| Ok((parcel.string()?, Variant::read(&mut parcel)?)))
            .collect::<Result<_>>()?;
        Ok(values.get_or_init(|| read))
    }

    /// The value of a name.
    pub fn get(&self, name: &str) -> Option<&Variant> {
        let values = self.values().ok()?;
        let found = values.iter().find(|(known, _)| known == name);
        found.map(|(_, value)| value)
    }

    /// The text of a name, whether Java gave it styles or not.
    pub fn text(&self, name: &str) -> Option<String> {
        match self.get(name)? {
            Variant::Text(text) | Variant::CharSequence(text) => Some(text.clone()),
            _ => None,
        }
    }

    /// The number of a name.
    pub fn int(&self, name: &str) -> Option<i32> {
        match self.get(name)? {
            Variant::Int(value) => Some(*value),
            _ => None,
        }
    }

    /// The truth value of a name.
    pub fn bool(&self, name: &str) -> Option<bool> {
        match self.get(name)? {
            Variant::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// The texts of a name.
    pub fn texts(&self, name: &str) -> Option<Vec<String>> {
        match self.get(name)? {
            Variant::Texts(texts) => Some(texts.clone()),
            _ => None,
        }
    }

    /// The values of a list with a name.
    pub fn list(&self, name: &str) -> Option<Vec<Variant>> {
        const LIST: i32 = 11;
        match self.get(name)? {
            Variant::Other {
                kind: LIST,
                contents,
            } => {
                let mut parcel = Reader::from(contents.clone());
                let _len = parcel.i32().ok()?;
                parcel.list(Variant::read).ok()
            }
            _ => None,
        }
    }

    /// The object of a name, if it can be read as one of this kind.
    pub fn parcelable<T: Parcelable>(&self, name: &str) -> Option<T> {
        self.get(name)?.as_parcelable()
    }

    pub(crate) fn write_optional(bundle: Option<&Self>, parcel: &mut Writer) {
        match bundle {
            Some(bundle) => bundle.write(parcel),
            None => parcel.i32(-1),
        }
    }

    pub(crate) fn read_optional(parcel: &mut Reader) -> Result<Option<Self>> {
        let Ok(len) = usize::try_from(parcel.i32()?) else {
            return Ok(None);
        };
        if len == 0 {
            return Ok(Some(Self::new()));
        }
        if !matches!(parcel.i32()?, MAGIC | NATIVE_MAGIC) {
            return Err(Error::Parcel);
        }
        let section = parcel.section(len)?;
        let has_intent = parcel.bool()?;
        Ok(Some(Self(Contents::Received {
            section,
            has_intent,
            values: Arc::default(),
        })))
    }
}

/// What Java's `String.hashCode` makes of a text, by which Android sorts names.
pub fn java_hash(text: &str) -> i32 {
    let units = text.encode_utf16();
    units.fold(0, |hash: i32, unit| {
        hash.wrapping_mul(31).wrapping_add(unit.into())
    })
}

impl Parcelable for Bundle {
    fn write(&self, parcel: &mut Writer) {
        if self.is_empty() {
            return parcel.i32(0);
        }
        let has_intent = match &self.0 {
            Contents::Received {
                section,
                has_intent,
                ..
            } => {
                parcel.i32(section.len() as i32);
                parcel.i32(MAGIC);
                parcel.append(section);
                *has_intent
            }
            Contents::Known(values) => {
                let at = parcel.len();
                parcel.i32(0);
                parcel.i32(MAGIC);
                let start = parcel.len();
                let mut values: Vec<_> = values.iter().collect();
                values.sort_by_key(|(name, _)| java_hash(name));
                parcel.list(values, |parcel, (name, value)| {
                    parcel.string(name);
                    value.write(parcel);
                });
                parcel.set_i32(at, (parcel.len() - start) as i32);
                false
            }
        };
        parcel.bool(has_intent);
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        Self::read_optional(parcel).map(Option::unwrap_or_default)
    }
}

impl Variant {
    /// An object of a class of Java.
    pub fn parcelable(class: &str, value: &impl Parcelable) -> Self {
        let mut contents = Writer::new();
        value.write(&mut contents);
        Self::Parcelable {
            class: class.to_owned(),
            contents,
        }
    }

    /// The object, if it can be read as one of this kind.
    pub fn as_parcelable<T: Parcelable>(&self) -> Option<T> {
        match self {
            Self::Parcelable { contents, .. } => T::read(&mut Reader::from(contents.clone())).ok(),
            _ => None,
        }
    }

    /// Writes the kind of the value, and the value.
    pub fn write(&self, parcel: &mut Writer) {
        let mut plain = |kind| parcel.i32(kind);
        match self {
            Self::Null => plain(-1),
            Self::Text(text) => {
                plain(0);
                parcel.string(text);
            }
            Self::Int(value) => {
                plain(1);
                parcel.i32(*value);
            }
            Self::Bundle(bundle) => {
                plain(3);
                bundle.write(parcel);
            }
            Self::Parcelable { class, contents } => {
                plain(4);
                let at = parcel.len();
                parcel.i32(0);
                parcel.string(class);
                parcel.append(contents);
                parcel.set_i32(at, (parcel.len() - at - size_of::<i32>()) as i32);
            }
            Self::Parcelables(values) => {
                plain(16);
                let at = parcel.len();
                parcel.i32(0);
                parcel.list(values, |parcel, value| match value {
                    Self::Parcelable { class, contents } => {
                        parcel.string(class);
                        parcel.append(contents);
                    }
                    _ => parcel.i32(-1),
                });
                parcel.set_i32(at, (parcel.len() - at - size_of::<i32>()) as i32);
            }
            Self::Long(value) => {
                plain(6);
                parcel.i64(*value);
            }
            Self::Float(value) => {
                plain(7);
                parcel.f32(*value);
            }
            Self::Double(value) => {
                plain(8);
                parcel.f64(*value);
            }
            Self::Bool(value) => {
                plain(9);
                parcel.bool(*value);
            }
            Self::CharSequence(text) => {
                plain(10);
                parcel.i32(1);
                parcel.string8(Some(text));
            }
            Self::Bytes(bytes) => {
                plain(13);
                parcel.bytes(Some(bytes));
            }
            Self::Texts(texts) => {
                plain(14);
                parcel.list(texts, |parcel, text| parcel.string(text));
            }
            Self::Object(object) => {
                plain(15);
                parcel.binder(object.as_ref());
            }
            Self::Ints(values) => {
                plain(18);
                parcel.list(values, |parcel, value| parcel.i32(*value));
            }
            Self::Longs(values) => {
                plain(19);
                parcel.list(values, |parcel, value| parcel.i64(*value));
            }
            Self::Other { kind, contents } => {
                plain(*kind);
                parcel.append(contents);
            }
        }
    }

    /// Reads the kind of a value, and the value.
    pub fn read(parcel: &mut Reader) -> Result<Self> {
        const WITH_LENGTH: [i32; 7] = [2, 4, 11, 12, 16, 17, 21];
        let kind = parcel.i32()?;
        Ok(match kind {
            -1 => Self::Null,
            0 => parcel.optional_string()?.map_or(Self::Null, Self::Text),
            1 => Self::Int(parcel.i32()?),
            3 => Self::Bundle(Bundle::read(parcel)?),
            4 => {
                let len = parcel.len()?.ok_or(Error::Parcel)?;
                let end = parcel.position() + len;
                match parcel.optional_string()? {
                    Some(class) => {
                        let rest = end.checked_sub(parcel.position()).ok_or(Error::Parcel)?;
                        let contents = parcel.section(rest)?;
                        Self::Parcelable { class, contents }
                    }
                    None => Self::Null,
                }
            }
            6 => Self::Long(parcel.i64()?),
            7 => Self::Float(parcel.f32()?),
            8 => Self::Double(parcel.f64()?),
            9 => Self::Bool(parcel.bool()?),
            10 => {
                let is_plain = parcel.bool()?;
                let text = parcel.string8()?.unwrap_or_default();
                if !is_plain && parcel.i32()? != 0 {
                    return Err(Error::Parcel);
                }
                Self::CharSequence(text)
            }
            13 => Self::Bytes(parcel.bytes()?.unwrap_or_default()),
            14 => {
                let texts = parcel.list(Reader::optional_string)?;
                Self::Texts(texts.into_iter().flatten().collect())
            }
            15 => Self::Object(parcel.binder()?),
            18 => Self::Ints(parcel.list(Reader::i32)?),
            19 => Self::Longs(parcel.list(Reader::i64)?),
            kind if WITH_LENGTH.contains(&kind) => {
                let len = parcel.len()?.ok_or(Error::Parcel)?;
                let mut contents = Writer::new();
                contents.i32(len as i32);
                contents.append(&parcel.section(len)?);
                Self::Other { kind, contents }
            }
            5 | 20 | 29 => Self::Other {
                kind,
                contents: parcel.section(size_of::<i32>())?,
            },
            _ => return Err(Error::Parcel),
        })
    }
}
