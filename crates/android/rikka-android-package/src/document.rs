use crate::pool::Pool;
use crate::read::{Bytes, Value};
use crate::{Error, Result};

const DOCUMENT: u16 = 0x0003;
const TEXTS: u16 = 0x0001;
const NUMBERS: u16 = 0x0180;
const START: u16 = 0x0102;
const END: u16 = 0x0103;
const ATTRIBUTE_LEN: usize = 20;
const NAMELESS: u32 = u32::MAX;

/// An XML document as packages hold it.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub root: Element,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<Attribute>,
    pub children: Vec<Element>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attribute {
    pub name: String,
    /// The number of the attribute, if it is one of Android's or of a library.
    pub number: Option<u32>,
    pub value: Value,
    /// The text as it was written, if the value came from one.
    pub text: Option<String>,
}

impl Document {
    /// Reads a document in Android's binary form.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        Self::parse(Bytes(bytes)).ok_or(Error::Broken("document"))
    }

    fn parse(bytes: Bytes<'_>) -> Option<Self> {
        if bytes.u16(0)? != DOCUMENT {
            return None;
        }
        let mut texts = Pool::default();
        let mut numbers = Vec::new();
        let mut open = vec![Element::default()];
        for (kind, chunk) in bytes.from(bytes.header_len()?)?.chunks() {
            match kind {
                TEXTS => texts = Pool::read(chunk)?,
                NUMBERS => {
                    let all = chunk.0.get(chunk.header_len()?..)?.chunks_exact(4);
                    numbers = all
                        .map(|number| {
                            u32::from_le_bytes([number[0], number[1], number[2], number[3]])
                        })
                        .collect();
                }
                START => open.push(element(chunk, &texts, &numbers)?),
                END => {
                    let element = open.pop()?;
                    open.last_mut()?.children.push(element);
                }
                _ => {}
            }
        }
        while open.len() > 1 {
            let element = open.pop()?;
            open.last_mut()?.children.push(element);
        }
        let root = open.pop()?.children.into_iter().next()?;
        Some(Self { root })
    }
}

fn element(chunk: Bytes<'_>, texts: &Pool, numbers: &[u32]) -> Option<Element> {
    let body = chunk.from(chunk.header_len()?)?;
    let start = usize::from(body.u16(8)?);
    let each = usize::from(body.u16(10)?).max(ATTRIBUTE_LEN);
    let count = usize::from(body.u16(12)?);
    let attribute = |index: usize| {
        let at = body.from(start + index * each)?;
        let name = at.u32(4)?;
        let raw = at.u32(8)?;
        let data = at.u32(16)?;
        Some(Attribute {
            name: texts.owned(name).unwrap_or_default(),
            number: numbers
                .get(name as usize)
                .copied()
                .filter(|number| *number != 0),
            value: Value::new(at.u8(15)?, data, |index| texts.owned(index)),
            text: (raw != NAMELESS).then(|| texts.owned(raw)).flatten(),
        })
    };
    Some(Element {
        name: texts.owned(body.u32(4)?)?,
        attributes: (0..count).map(attribute).collect::<Option<_>>()?,
        children: Vec::new(),
    })
}

impl Element {
    /// The attribute with a number of Android's.
    pub fn attribute(&self, number: u32) -> Option<&Attribute> {
        self.attributes
            .iter()
            .find(|attribute| attribute.number == Some(number))
    }

    /// The text of an attribute that has no namespace.
    pub fn plain(&self, name: &str) -> Option<&str> {
        let found = self
            .attributes
            .iter()
            .find(|attribute| attribute.number.is_none() && attribute.name == name)?;
        match &found.value {
            Value::Text(text) => Some(text),
            _ => found.text.as_deref(),
        }
    }

    /// The elements inside with a name.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.children.iter().filter(move |child| child.name == name)
    }
}
