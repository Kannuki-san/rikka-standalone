use std::collections::BTreeSet;

pub(crate) const BOOLEAN: u8 = 0x01;
pub(crate) const INTEGER: u8 = 0x02;
pub(crate) const BITS: u8 = 0x03;
pub(crate) const BYTES: u8 = 0x04;
pub(crate) const ENUMERATED: u8 = 0x0a;
pub(crate) const UTF8_TEXT: u8 = 0x0c;
pub(crate) const UTC_TIME: u8 = 0x17;
pub(crate) const LONG_TIME: u8 = 0x18;
pub(crate) const SEQUENCE: u8 = 0x30;
pub(crate) const SET: u8 = 0x31;
pub(crate) const NULL: [u8; 2] = [0x05, 0];
pub(crate) const TRUE: [u8; 3] = [BOOLEAN, 1, 0xff];
pub(crate) const FALSE: [u8; 3] = [BOOLEAN, 1, 0];

const CONTEXT: u8 = 0xa0;
const LONG_TAG: u8 = 0x1f;
const MORE: u8 = 0x80;

fn with_head(head: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let len: usize = parts.iter().map(|part| part.len()).sum();
    let mut bytes = head.to_vec();
    match len {
        0..0x80 => bytes.push(len as u8),
        _ => {
            let digits = len.to_be_bytes();
            let first = digits.iter().position(|digit| *digit != 0).unwrap_or(0);
            bytes.push(MORE | (digits.len() - first) as u8);
            bytes.extend(&digits[first..]);
        }
    }
    parts.iter().for_each(|part| bytes.extend(*part));
    bytes
}

pub(crate) fn value(kind: u8, parts: &[&[u8]]) -> Vec<u8> {
    with_head(&[kind], parts)
}

pub(crate) fn number(number: u64) -> Vec<u8> {
    let digits = u128::from(number).to_be_bytes();
    let used = digits.iter().position(|digit| *digit != 0);
    let used = used.unwrap_or(digits.len() - 1);
    let first = used - usize::from(digits[used] >= MORE);
    value(INTEGER, &[&digits[first..]])
}

pub(crate) fn set(items: &BTreeSet<Vec<u8>>) -> Vec<u8> {
    let items: Vec<_> = items.iter().map(Vec::as_slice).collect();
    value(SET, &items)
}

pub(crate) fn explicit(tag: u32, contents: &[u8]) -> Vec<u8> {
    if tag < LONG_TAG.into() {
        return value(CONTEXT | tag as u8, &[contents]);
    }
    let mut head = vec![CONTEXT | LONG_TAG];
    let digits = (0..5).rev().map(|place| (tag >> (7 * place)) as u8 & 0x7f);
    let mut digits: Vec<_> = digits.skip_while(|digit| *digit == 0).collect();
    let last = digits.len() - 1;
    digits[..last].iter_mut().for_each(|digit| *digit |= MORE);
    head.extend(digits);
    with_head(&head, &[contents])
}
