use rikka_xml::{Content, Element};

use crate::error::{Error, Result};

/// What a C declaration makes of the type it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub base: String,
    /// From what the declared thing is to what it finally leads to.
    pub pointers: Vec<Pointer>,
    pub arrays: Vec<Length>,
    pub bits: Option<u32>,
    pub is_constant: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Constant,
    Mutable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Length {
    Number(u32),
    Constant(String),
}

impl Declaration {
    #[must_use]
    pub fn is_plain(&self) -> bool {
        self.pointers.is_empty() && self.arrays.is_empty() && self.bits.is_none()
    }

    pub(crate) fn read(node: &Element<'_>) -> Result<(Self, String)> {
        let lacks = |attribute| Error::Lacks {
            element: node.name().to_owned(),
            attribute,
        };
        let mut base = None;
        let mut name = None;
        let mut before = String::new();
        let mut between = String::new();
        let mut arrays = Vec::new();
        let mut bits = None;
        for content in node.contents() {
            match content {
                Content::Element(child) => match child.name() {
                    "type" => base = Some(child.text().into_owned()),
                    "name" => name = Some(child.text().into_owned()),
                    "enum" => arrays.push(Length::Constant(child.text().into_owned())),
                    _ => {}
                },
                Content::Text(text) if name.is_some() => {
                    let text = text.trim();
                    if let Some(width) = text.strip_prefix(':') {
                        bits = Some(number(width.trim())?);
                    }
                    for length in text.split(['[', ']']).map(str::trim) {
                        if !length.is_empty() && length.bytes().all(|byte| byte.is_ascii_digit()) {
                            arrays.push(Length::Number(number(length)?));
                        }
                    }
                }
                Content::Text(text) if base.is_some() => between.push_str(text),
                Content::Text(text) => before.push_str(text),
            }
        }
        let is_constant = before.contains("const");
        if bits.is_some() {
            arrays.clear();
        }
        Ok((
            Self {
                base: base.ok_or_else(|| lacks("type"))?,
                pointers: pointers(&between, is_constant),
                arrays,
                bits,
                is_constant,
            },
            name.ok_or_else(|| lacks("name"))?,
        ))
    }
}

fn pointers(text: &str, is_constant: bool) -> Vec<Pointer> {
    let mut found = Vec::new();
    let mut constant = is_constant;
    for part in text.split_inclusive('*').filter(|part| part.contains('*')) {
        constant |= part.contains("const");
        found.push(match constant {
            true => Pointer::Constant,
            false => Pointer::Mutable,
        });
        constant = false;
    }
    found.reverse();
    found
}

pub(crate) fn number(text: &str) -> Result<u32> {
    text.parse().map_err(|_| Error::Number(text.to_owned()))
}
