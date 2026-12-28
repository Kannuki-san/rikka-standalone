pub(crate) const SEQUENCE: u8 = 0x30;
pub(crate) const SET: u8 = 0x31;
pub(crate) const BIT_STRING: u8 = 0x03;
pub(crate) const INTEGER: u8 = 0x02;
pub(crate) const OCTETS: u8 = 0x04;
pub(crate) const NAME: u8 = 0x06;
pub(crate) const FIRST: u8 = 0xa0;

pub(crate) struct Element<'a> {
    pub(crate) tag: u8,
    pub(crate) contents: &'a [u8],
    pub(crate) whole: &'a [u8],
}

pub(crate) fn next<'a>(rest: &mut &'a [u8]) -> Option<Element<'a>> {
    let start = *rest;
    let (&tag, after) = rest.split_first()?;
    let (&first, after) = after.split_first()?;
    let (len, after) = match first {
        0..=0x7f => (usize::from(first), after),
        _ => {
            let (digits, after) = after.split_at_checked(usize::from(first & 0x7f))?;
            let len = digits.iter().try_fold(0_usize, |len, digit| {
                Some(len.checked_mul(256)? + usize::from(*digit))
            })?;
            (len, after)
        }
    };
    let (contents, after) = after.split_at_checked(len)?;
    *rest = after;
    Some(Element {
        tag,
        contents,
        whole: &start[..start.len() - after.len()],
    })
}

pub(crate) fn element<'a>(rest: &mut &'a [u8], tag: u8) -> Option<&'a [u8]> {
    next(rest)
        .filter(|found| found.tag == tag)
        .map(|found| found.contents)
}

pub(crate) fn all(mut contents: &[u8]) -> impl Iterator<Item = Element<'_>> {
    std::iter::from_fn(move || next(&mut contents))
}

/// The key a certificate vouches for.
pub(crate) fn key_of(mut certificate: &[u8]) -> Option<&[u8]> {
    const BEFORE_KEY: usize = 5;
    let mut parts = element(&mut certificate, SEQUENCE)?;
    let signed = element(&mut parts, SEQUENCE)?;
    let mut parts = all(signed).skip_while(|part| part.tag == FIRST);
    let key = parts.nth(BEFORE_KEY)?;
    (key.tag == SEQUENCE).then_some(key.whole)
}
