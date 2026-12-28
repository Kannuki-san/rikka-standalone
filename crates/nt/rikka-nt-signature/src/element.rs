use crate::{Error, Result};

pub(crate) mod tag {
    pub(crate) const INTEGER: u8 = 0x02;
    pub(crate) const BITS: u8 = 0x03;
    pub(crate) const OCTETS: u8 = 0x04;
    pub(crate) const NAME: u8 = 0x06;
    pub(crate) const SEQUENCE: u8 = 0x30;
    pub(crate) const SET: u8 = 0x31;
    pub(crate) const FIRST: u8 = 0xa0;
    pub(crate) const SECOND: u8 = 0xa1;
    pub(crate) const FOURTH: u8 = 0xa3;
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Element<'a> {
    pub(crate) tag: u8,
    pub(crate) whole: &'a [u8],
    pub(crate) body: &'a [u8],
}

fn split(bytes: &[u8]) -> Option<(Element<'_>, &[u8])> {
    const IS_LONG: u8 = 0x80;
    const MOST_LEN_BYTES: usize = 4;
    let (&tag, rest) = bytes.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (len, rest) = if first & IS_LONG == 0 {
        (usize::from(first), rest)
    } else {
        let count = usize::from(first & !IS_LONG);
        let (len, rest) = rest.split_at_checked(count)?;
        let is_known = (1..=MOST_LEN_BYTES).contains(&count);
        let len = len
            .iter()
            .fold(0, |len, &byte| len << 8 | usize::from(byte));
        (is_known.then_some(len)?, rest)
    };
    let (body, after) = rest.split_at_checked(len)?;
    let whole = &bytes[..bytes.len() - after.len()];
    Some((Element { tag, whole, body }, after))
}

#[derive(Clone, Debug)]
pub(crate) struct Elements<'a>(&'a [u8]);

impl<'a> Iterator for Elements<'a> {
    type Item = Element<'a>;

    fn next(&mut self) -> Option<Element<'a>> {
        let (element, rest) = split(self.0)?;
        self.0 = rest;
        Some(element)
    }
}

impl<'a> Elements<'a> {
    pub(crate) fn of(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    pub(crate) fn expect(&mut self, tag: u8) -> Result<Element<'a>> {
        self.next()
            .filter(|element| element.tag == tag)
            .ok_or(Error::Damaged)
    }

    pub(crate) fn take_if(&mut self, tag: u8) -> Option<Element<'a>> {
        let (element, rest) = split(self.0).filter(|(element, _)| element.tag == tag)?;
        self.0 = rest;
        Some(element)
    }
}

impl<'a> Element<'a> {
    pub(crate) fn inside(self) -> Elements<'a> {
        Elements(self.body)
    }

    pub(crate) fn named(self) -> Result<(&'a [u8], Elements<'a>)> {
        let mut inside = self.inside();
        let name = inside.expect(tag::NAME)?.body;
        Ok((name, inside))
    }
}
