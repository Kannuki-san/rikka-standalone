use std::fs::File;
use std::io::{self, Read as _, Seek as _, SeekFrom};

use p256::ecdsa::signature::hazmat::PrehashVerifier as _;
use rsa::{BoxedUint, Pkcs1v15Sign, Pss, PublicKey};
use sha2::{Sha256, Sha512};

use crate::der::{BIT_STRING, INTEGER, SEQUENCE, element, key_of};
use crate::read::Bytes;
use crate::{Error, Result};

const BLOCK_MAGIC: &[u8] = b"APK Sig Block 42";
const BLOCK_TAIL_LEN: u64 = 24;
const END_MAGIC: u32 = 0x0605_4b50;
const END_LEN: u64 = 22;
const LONGEST_COMMENT: u64 = u16::MAX as u64;
const DIRECTORY_AT: usize = 16;
const LONGEST_BLOCK: u64 = 64 << 20;

const SECOND: u32 = 0x7109_871a;
const THIRD: u32 = 0xf053_68c0;
const THIRD_FOR_NEWER: u32 = 0x1b93_ad61;
const ROTATION: u32 = 0x3ba0_6f8c;
const ROTATION_VERSION: u32 = 1;
const CHUNK_LEN: usize = 1 << 20;

/// Who vouches for a package. Updates have to come from the same signer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signer {
    /// The certificate in DER.
    pub certificate: Vec<u8>,
    /// Which of Android's ways to sign was used.
    pub scheme: i32,
    /// What the signer used before and handed over from, the first one first.
    pub past: Vec<Predecessor>,
}

/// A certificate a signer used before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Predecessor {
    /// The certificate in DER.
    pub certificate: Vec<u8>,
    /// What it is still trusted with, as the bits Android has for that.
    pub capabilities: u32,
}

struct Checked {
    hash: Hash,
    digest: Vec<u8>,
    certificate: Vec<u8>,
    past: Vec<Predecessor>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hash {
    Sha1,
    Sha256,
    Sha512,
}

impl Hash {
    pub(crate) fn of(self, parts: &[&[u8]]) -> Vec<u8> {
        fn digest<D: sha2::Digest>(parts: &[&[u8]]) -> Vec<u8> {
            let mut digest = D::new();
            parts.iter().for_each(|part| digest.update(part));
            digest.finalize().to_vec()
        }
        match self {
            Self::Sha1 => digest::<sha1::Sha1>(parts),
            Self::Sha256 => digest::<Sha256>(parts),
            Self::Sha512 => digest::<Sha512>(parts),
        }
    }
}

struct Layout {
    block: Vec<u8>,
    block_at: u64,
    directory_at: u64,
    end: Vec<u8>,
    end_at: u64,
}

pub(crate) fn signers(file: &mut File, sdk: u32, is_trusted: bool) -> Result<Vec<Signer>> {
    let layout = Layout::find(file)?.ok_or(Error::Unsigned)?;
    let (signers, scheme) = signers_for(&layout.block, sdk)?;
    signers
        .into_iter()
        .map(|signer| {
            let checked = check(signer, scheme)?;
            if !is_trusted && layout.digest(file, checked.hash)? != checked.digest {
                return Err(Error::Signature);
            }
            Ok(Signer {
                certificate: checked.certificate,
                scheme,
                past: checked.past,
            })
        })
        .collect()
}

fn signers_for(block: &[u8], sdk: u32) -> Result<(Vec<Bytes<'_>>, i32)> {
    let broken = || Error::Broken("signature");
    let pairs = pairs(block).ok_or_else(broken)?;
    for (kind, scheme) in [(THIRD_FOR_NEWER, 3), (THIRD, 3), (SECOND, 2)] {
        let Some((_, value)) = pairs.iter().find(|(known, _)| *known == kind) else {
            continue;
        };
        let mut signers = field(&mut Bytes(value))
            .and_then(items)
            .ok_or_else(broken)?;
        if scheme == 3 {
            signers.retain(|signer| is_for(*signer, sdk) == Some(true));
        }
        if !signers.is_empty() {
            return Ok((signers, scheme));
        }
    }
    Err(Error::Unsigned)
}

fn is_for(mut signer: Bytes<'_>, sdk: u32) -> Option<bool> {
    field(&mut signer)?;
    Some((signer.u32(0)?..=signer.u32(4)?).contains(&sdk))
}

impl Layout {
    fn find(file: &mut File) -> io::Result<Option<Self>> {
        let len = file.seek(SeekFrom::End(0))?;
        let tail_len = len.min(END_LEN + LONGEST_COMMENT);
        let tail = read_at(file, len - tail_len, tail_len)?;
        let is_end = |at: &usize| {
            let end = Bytes(&tail[*at..]);
            let comment = end.u16(20).map(usize::from);
            end.u32(0) == Some(END_MAGIC) && comment == Some(end.0.len() - END_LEN as usize)
        };
        let last = tail_len.saturating_sub(END_LEN) as usize;
        let Some(at) = (0..=last).rev().find(is_end) else {
            return Ok(None);
        };
        let end = tail[at..].to_vec();
        let end_at = len - tail_len + at as u64;
        let directory_at = u64::from(Bytes(&end).u32(DIRECTORY_AT).unwrap_or_default());
        if directory_at < BLOCK_TAIL_LEN || directory_at > end_at {
            return Ok(None);
        }
        let head = read_at(file, directory_at - BLOCK_TAIL_LEN, BLOCK_TAIL_LEN)?;
        if &head[8..] != BLOCK_MAGIC {
            return Ok(None);
        }
        let block_len = Bytes(&head).u64(0).unwrap_or_default();
        let block_at = directory_at.checked_sub(block_len.saturating_add(8));
        let Some(block_at) = block_at.filter(|_| (24..LONGEST_BLOCK).contains(&block_len)) else {
            return Ok(None);
        };
        let block = read_at(file, block_at + 8, block_len - BLOCK_TAIL_LEN)?;
        Ok(Some(Self {
            block,
            block_at,
            directory_at,
            end,
            end_at,
        }))
    }

    fn digest(&self, file: &mut File, hash: Hash) -> io::Result<Vec<u8>> {
        let mut end = self.end.clone();
        let place = (self.block_at as u32).to_le_bytes();
        end[DIRECTORY_AT..DIRECTORY_AT + 4].copy_from_slice(&place);
        let mut chunks = Vec::new();
        let mut count = 0_u32;
        let mut add = |chunk: &[u8]| {
            let len = (chunk.len() as u32).to_le_bytes();
            chunks.extend(hash.of(&[&[0xa5], &len, chunk]));
            count += 1;
        };
        for (start, stop) in [(0, self.block_at), (self.directory_at, self.end_at)] {
            file.seek(SeekFrom::Start(start))?;
            let mut rest = file.by_ref().take(stop - start);
            let mut chunk = Vec::with_capacity(CHUNK_LEN);
            loop {
                chunk.clear();
                rest.by_ref()
                    .take(CHUNK_LEN as u64)
                    .read_to_end(&mut chunk)?;
                if chunk.is_empty() {
                    break;
                }
                add(&chunk);
            }
        }
        end.chunks(CHUNK_LEN).for_each(&mut add);
        Ok(hash.of(&[&[0x5a], &count.to_le_bytes(), &chunks]))
    }
}

fn read_at(file: &mut File, at: u64, len: u64) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(at))?;
    let mut bytes = vec![0; len as usize];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn pairs(block: &[u8]) -> Option<Vec<(u32, &[u8])>> {
    let mut rest = Bytes(block);
    let mut pairs = Vec::new();
    while !rest.0.is_empty() {
        let len = usize::try_from(rest.u64(0)?).ok()?;
        let pair = Bytes(rest.0.get(8..8_usize.checked_add(len)?)?);
        pairs.push((pair.u32(0)?, &pair.0[4..]));
        rest = rest.from(8 + len)?;
    }
    Some(pairs)
}

fn field<'a>(rest: &mut Bytes<'a>) -> Option<Bytes<'a>> {
    let len = rest.u32(0)? as usize;
    let field = rest.0.get(4..4_usize.checked_add(len)?)?;
    *rest = rest.from(4 + len)?;
    Some(Bytes(field))
}

fn items(mut all: Bytes<'_>) -> Option<Vec<Bytes<'_>>> {
    let mut items = Vec::new();
    while !all.0.is_empty() {
        items.push(field(&mut all)?);
    }
    Some(items)
}

fn check(mut signer: Bytes<'_>, scheme: i32) -> Result<Checked> {
    let broken = || Error::Broken("signature");
    let signed = field(&mut signer).ok_or_else(broken)?;
    let versions = signer.u64(0);
    if scheme == 3 {
        signer = signer.from(8).ok_or_else(broken)?;
    }
    let signatures = field(&mut signer).and_then(items).ok_or_else(broken)?;
    let key = field(&mut signer).ok_or_else(broken)?;
    let mut parts = signed;
    let digests = field(&mut parts).and_then(items).ok_or_else(broken)?;
    let certificates = field(&mut parts).and_then(items).ok_or_else(broken)?;
    let certificate = certificates.first().ok_or_else(broken)?.0;
    let pair = |mut item: Bytes<'_>| {
        let algorithm = item.u32(0)?;
        item = item.from(4)?;
        Some((algorithm, field(&mut item)?.0.to_vec()))
    };
    let mut checked = None;
    for item in signatures {
        let (algorithm, signature) = pair(item).ok_or_else(broken)?;
        let Some((hash, is_valid)) = verify_with(key.0, algorithm, signed.0, &signature) else {
            continue;
        };
        if !is_valid {
            return Err(Error::Signature);
        }
        let digest = digests
            .iter()
            .filter_map(|item| pair(*item))
            .find(|(known, _)| *known == algorithm)
            .ok_or_else(broken)?;
        checked = Some((hash, digest.1));
    }
    let (hash, digest) = checked.ok_or(Error::Signature)?;
    if key_of(certificate) != Some(key.0) {
        return Err(Error::Signature);
    }
    let mut past = Vec::new();
    if scheme == 3 {
        if parts.u64(0) != versions {
            return Err(Error::Signature);
        }
        parts = parts.from(8).ok_or_else(broken)?;
        let attributes = field(&mut parts).and_then(items).ok_or_else(broken)?;
        let rotation = attributes
            .into_iter()
            .find(|attribute| attribute.u32(0) == Some(ROTATION));
        if let Some(rotation) = rotation.and_then(|rotation| rotation.from(4)) {
            past = predecessors(rotation, certificate)?;
        }
    }
    Ok(Checked {
        hash,
        digest,
        certificate: certificate.to_vec(),
        past,
    })
}

fn predecessors(rotation: Bytes<'_>, current: &[u8]) -> Result<Vec<Predecessor>> {
    let broken = || Error::Broken("signature");
    if rotation.u32(0) != Some(ROTATION_VERSION) {
        return Err(broken());
    }
    let steps = rotation.from(4).and_then(items).ok_or_else(broken)?;
    let mut known: Vec<(&[u8], u32, u32)> = Vec::new();
    for mut step in steps {
        let signed = field(&mut step).ok_or_else(broken)?;
        let capabilities = step.u32(0).ok_or_else(broken)?;
        let algorithm = step.u32(4).ok_or_else(broken)?;
        step = step.from(8).ok_or_else(broken)?;
        let signature = field(&mut step).ok_or_else(broken)?;
        let mut parts = signed;
        let certificate = field(&mut parts).ok_or_else(broken)?.0;
        if let Some((before, by, _)) = known.last() {
            let key = key_of(before).ok_or_else(broken)?;
            let verified = verify_with(key, *by, signed.0, signature.0);
            let is_handed_over = verified.is_some_and(|(_, is_valid)| is_valid);
            if parts.u32(0) != Some(*by) || !is_handed_over {
                return Err(Error::Signature);
            }
        }
        known.push((certificate, algorithm, capabilities));
    }
    match known.pop() {
        Some((last, ..)) if last == current => Ok(known
            .into_iter()
            .map(|(certificate, _, capabilities)| Predecessor {
                certificate: certificate.to_vec(),
                capabilities,
            })
            .collect()),
        _ => Err(Error::Signature),
    }
}

fn verify_with(key: &[u8], algorithm: u32, data: &[u8], signature: &[u8]) -> Option<(Hash, bool)> {
    let hash = match algorithm {
        0x0101 | 0x0103 | 0x0201 => Hash::Sha256,
        0x0102 | 0x0104 | 0x0202 => Hash::Sha512,
        _ => return None,
    };
    let hashed = hash.of(&[data]);
    let is_valid = match (algorithm, hash) {
        (0x0201 | 0x0202, _) => is_by_curve(key, &hashed, signature)?,
        (0x0101, _) => rsa_key(key)?
            .verify(Pss::<Sha256>::new(), &hashed, signature)
            .is_ok(),
        (0x0102, _) => rsa_key(key)?
            .verify(Pss::<Sha512>::new(), &hashed, signature)
            .is_ok(),
        _ => is_by_number(key, hash, &hashed, signature)?,
    };
    Some((hash, is_valid))
}

fn is_by_curve(key: &[u8], hashed: &[u8], signature: &[u8]) -> Option<bool> {
    let key = p256::ecdsa::VerifyingKey::from_sec1_bytes(subject_key(key)?).ok()?;
    let signature = p256::ecdsa::Signature::from_der(signature).ok()?;
    Some(key.verify_prehash(hashed, &signature).is_ok())
}

fn is_by_number(key: &[u8], hash: Hash, hashed: &[u8], signature: &[u8]) -> Option<bool> {
    let padding = match hash {
        Hash::Sha1 => Pkcs1v15Sign::new::<sha1::Sha1>(),
        Hash::Sha256 => Pkcs1v15Sign::new::<Sha256>(),
        Hash::Sha512 => Pkcs1v15Sign::new::<Sha512>(),
    };
    Some(rsa_key(key)?.verify(padding, hashed, signature).is_ok())
}

pub(crate) fn verify_plainly(key: &[u8], hash: Hash, data: &[u8], signature: &[u8]) -> bool {
    let hashed = hash.of(&[data]);
    is_by_number(key, hash, &hashed, signature)
        .or_else(|| is_by_curve(key, &hashed, signature))
        .unwrap_or(false)
}

fn subject_key(mut key: &[u8]) -> Option<&[u8]> {
    let mut parts = element(&mut key, SEQUENCE)?;
    element(&mut parts, SEQUENCE)?;
    element(&mut parts, BIT_STRING)?
        .split_first()
        .map(|(_, bits)| bits)
}

fn rsa_key(key: &[u8]) -> Option<PublicKey> {
    let mut bits = subject_key(key)?;
    let mut numbers = element(&mut bits, SEQUENCE)?;
    let modulus = element(&mut numbers, INTEGER)?;
    let exponent = element(&mut numbers, INTEGER)?;
    let number = |bytes: &[u8]| BoxedUint::from_be_slice_vartime(bytes);
    PublicKey::new(number(modulus), number(exponent)).ok()
}
