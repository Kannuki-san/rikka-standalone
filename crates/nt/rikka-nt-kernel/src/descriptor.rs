use rikka_nt_abi::NtStatus;

use crate::cpu::User;
use crate::security::Sid;

pub(crate) mod part {
    pub(crate) const OWNER: u32 = 1;
    pub(crate) const GROUP: u32 = 2;
    pub(crate) const ACCESS: u32 = 4;
    pub(crate) const AUDIT: u32 = 8;
    pub(crate) const LABEL: u32 = 0x10;
    pub(crate) const PROTECTED_ACCESS: u32 = 0x8000_0000;
    pub(crate) const UNPROTECTED_ACCESS: u32 = 0x2000_0000;
}

const HAS_ACCESS: u16 = 0x0004;
const HAS_AUDIT: u16 = 0x0010;
const ACCESS_IS_INHERITED: u16 = 0x0400;
const ACCESS_IS_PROTECTED: u16 = 0x1000;
const IS_RELATIVE: u16 = 0x8000;
const HEADER_LEN: usize = 20;

#[derive(Clone, Debug, Default)]
pub(crate) struct Parts {
    owner: Option<Vec<u8>>,
    group: Option<Vec<u8>>,
    audit: Option<Vec<u8>>,
    access: Option<Vec<u8>>,
    marks: u16,
}

fn list_len(header: [u16; 4]) -> usize {
    header[1].into()
}

impl Parts {
    pub(crate) fn usual(owner: &Sid, group: &Sid, access: Vec<u8>) -> Self {
        Self {
            owner: Some(owner.to_bytes()),
            group: Some(group.to_bytes()),
            audit: None,
            access: Some(access),
            marks: 0,
        }
    }

    pub(crate) fn with_label(self, integrity: &Sid, policy: u32) -> Self {
        const LIST_REVISION: u16 = 2;
        const HEADER_LEN: usize = 8;
        const IS_LABEL: u16 = 0x11;
        let sid = integrity.to_bytes();
        let entry_len = HEADER_LEN + sid.len();
        let mut list: Vec<u8> = [LIST_REVISION, (HEADER_LEN + entry_len) as u16, 1, 0]
            .into_iter()
            .chain([IS_LABEL, entry_len as u16])
            .flat_map(u16::to_le_bytes)
            .collect();
        list.extend(policy.to_le_bytes());
        list.extend(sid);
        Self {
            audit: Some(list),
            ..self
        }
    }

    pub(crate) fn read(at: User<u8>) -> Result<Self, NtStatus> {
        let at = at.given().ok_or(NtStatus::INVALID_SECURITY_DESCR)?;
        let [_, control] = at.cast::<[u16; 2]>().read()?;
        let [owner, group, audit, access] = if control & IS_RELATIVE != 0 {
            let offsets = at.byte_offset(4).cast::<[u32; 4]>().read()?;
            offsets.map(|offset| match offset {
                0 => User::new(0),
                offset => at.byte_offset(offset as usize),
            })
        } else {
            at.byte_offset(8).cast::<[u64; 4]>().read()?.map(User::new)
        };
        let account = |at: User<u8>| {
            let at = at.given()?;
            Some(
                at.cast()
                    .read()
                    .and_then(|head| at.read_all(Sid::len_of(head))),
            )
        };
        let list = |mark: u16, at: User<u8>| {
            (control & mark != 0).then(|| match at.given() {
                Some(at) => at.read_all(list_len(at.cast().read()?)),
                None => Ok(Vec::new()),
            })
        };
        Ok(Self {
            owner: account(owner).transpose()?,
            group: account(group).transpose()?,
            audit: list(HAS_AUDIT, audit).transpose()?,
            access: list(HAS_ACCESS, access).transpose()?,
            marks: control & (ACCESS_IS_INHERITED | ACCESS_IS_PROTECTED),
        })
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let header = bytes.get(..HEADER_LEN)?;
        let control = u16::from_le_bytes([header[2], header[3]]);
        let (offsets, _) = header[4..].as_chunks();
        let rest = |index: usize| match u32::from_le_bytes(offsets[index]) {
            0 => None,
            offset => bytes.get(offset as usize..),
        };
        let account = |index: usize| {
            let bytes = rest(index)?;
            let len = Sid::len_of(bytes.first_chunk().copied()?);
            Some(bytes.get(..len)?.to_vec())
        };
        let list = |mark: u16, index: usize| {
            (control & mark != 0).then(|| {
                let list = rest(index).and_then(|bytes| {
                    let len = u16::from_le_bytes([*bytes.get(2)?, *bytes.get(3)?]);
                    bytes.get(..len.into())
                });
                list.unwrap_or_default().to_vec()
            })
        };
        Some(Self {
            owner: account(0),
            group: account(1),
            audit: list(HAS_AUDIT, 2),
            access: list(HAS_ACCESS, 3),
            marks: control & (ACCESS_IS_INHERITED | ACCESS_IS_PROTECTED),
        })
    }

    pub(crate) fn present(&self) -> u32 {
        let parts = [
            (part::OWNER, &self.owner),
            (part::GROUP, &self.group),
            (part::ACCESS, &self.access),
            (part::AUDIT, &self.audit),
        ];
        let there = parts.iter().filter(|(_, bytes)| bytes.is_some());
        there.fold(0, |all, (part, _)| all | part)
    }

    pub(crate) fn change(&mut self, given: Self, changed: u32) {
        if changed & part::OWNER != 0 {
            self.owner = given.owner;
        }
        if changed & part::GROUP != 0 {
            self.group = given.group;
        }
        if changed & (part::AUDIT | part::LABEL) != 0 {
            self.audit = given.audit;
        }
        if changed & part::ACCESS != 0 {
            self.access = given.access;
            self.marks = given.marks;
        }
        if changed & part::PROTECTED_ACCESS != 0 {
            self.marks |= ACCESS_IS_PROTECTED;
        }
        if changed & part::UNPROTECTED_ACCESS != 0 {
            self.marks &= !ACCESS_IS_PROTECTED;
        }
    }

    pub(crate) fn encode(&self, wanted: u32) -> Vec<u8> {
        const REVISION: u8 = 1;
        let mut control = IS_RELATIVE;
        let mut offsets = [0_u32; 4];
        let mut body: Vec<u8> = Vec::new();
        let parts = [
            (part::OWNER, &self.owner, 0),
            (part::GROUP, &self.group, 0),
            (part::AUDIT | part::LABEL, &self.audit, HAS_AUDIT),
            (part::ACCESS, &self.access, HAS_ACCESS | self.marks),
        ];
        for ((bits, part, mark), offset) in parts.into_iter().zip(&mut offsets) {
            let Some(part) = part.as_ref().filter(|_| wanted & bits != 0) else {
                continue;
            };
            control |= mark;
            if !part.is_empty() {
                *offset = (HEADER_LEN + body.len()) as u32;
                body.extend(part);
            }
        }
        let mut bytes = vec![REVISION, 0];
        bytes.extend(control.to_le_bytes());
        bytes.extend(offsets.iter().flat_map(|offset| offset.to_le_bytes()));
        bytes.extend(body);
        bytes
    }
}
