use std::collections::HashMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rikka_archive::Archive;

use crate::der::{FIRST, INTEGER, NAME, OCTETS, SEQUENCE, SET, all, element, key_of, next};
use crate::package::read;
use crate::signature::{Hash, Signer, verify_plainly};
use crate::{Error, Result};

const FOLDER: &str = "META-INF/";
const MANIFEST: &str = "META-INF/MANIFEST.MF";
const SCHEME: i32 = 1;
const STRIPPED: &str = "X-Android-APK-Signed";
const SHA1: &[u8] = &[0x2b, 0x0e, 0x03, 0x02, 0x1a];
const SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
const SHA512: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03];
const MESSAGE_DIGEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x04];

type Section = HashMap<String, String>;

fn sections(text: &[u8]) -> Vec<Section> {
    let text = String::from_utf8_lossy(text)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace("\n ", "");
    let sections = text.split("\n\n").map(|section| {
        let lines = section.lines().filter_map(|line| line.split_once(": "));
        lines
            .map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned()))
            .collect()
    });
    sections
        .filter(|section: &Section| !section.is_empty())
        .collect()
}

fn is_told(section: &Section, suffix: &str, bytes: &[u8]) -> bool {
    let known = [
        ("sha-512", Hash::Sha512),
        ("sha-256", Hash::Sha256),
        ("sha1", Hash::Sha1),
        ("sha-1", Hash::Sha1),
    ];
    let told = known.into_iter().find_map(|(name, hash)| {
        let told = section.get(&format!("{name}-digest{suffix}"))?;
        Some((hash, STANDARD.decode(told).ok()?))
    });
    told.is_some_and(|(hash, digest)| hash.of(&[bytes]) == digest)
}

struct Message<'a> {
    certificates: Vec<&'a [u8]>,
    signers: Vec<SignerInfo<'a>>,
}

struct SignerInfo<'a> {
    hash: Hash,
    attributes: Option<&'a [u8]>,
    signature: &'a [u8],
}

fn hash_of(mut algorithm: &[u8]) -> Option<Hash> {
    match element(&mut algorithm, NAME)? {
        SHA1 => Some(Hash::Sha1),
        SHA256 => Some(Hash::Sha256),
        SHA512 => Some(Hash::Sha512),
        _ => None,
    }
}

fn message(mut bytes: &[u8]) -> Option<Message<'_>> {
    let mut outer = element(&mut bytes, SEQUENCE)?;
    element(&mut outer, NAME)?;
    let mut inside = element(&mut outer, FIRST)?;
    let mut signed = element(&mut inside, SEQUENCE)?;
    element(&mut signed, INTEGER)?;
    element(&mut signed, SET)?;
    element(&mut signed, SEQUENCE)?;
    let mut certificates = Vec::new();
    let mut signers = Vec::new();
    for part in all(signed) {
        match part.tag {
            FIRST => certificates.extend(all(part.contents).map(|one| one.whole)),
            SET => {
                for signer in all(part.contents) {
                    signers.push(signer_info(signer.contents)?);
                }
            }
            _ => {}
        }
    }
    Some(Message {
        certificates,
        signers,
    })
}

fn signer_info(mut parts: &[u8]) -> Option<SignerInfo<'_>> {
    element(&mut parts, INTEGER)?;
    element(&mut parts, SEQUENCE)?;
    let hash = hash_of(element(&mut parts, SEQUENCE)?)?;
    let mut following = next(&mut parts)?;
    let mut attributes = None;
    if following.tag == FIRST {
        attributes = Some(following.whole);
        following = next(&mut parts)?;
    }
    Some(SignerInfo {
        hash,
        attributes: attributes.filter(|_| following.tag == SEQUENCE),
        signature: element(&mut parts, OCTETS)?,
    })
}

fn told_digest(attributes: &[u8]) -> Option<&[u8]> {
    let contents = next(&mut { attributes })?.contents;
    all(contents).find_map(|attribute| {
        let mut parts = attribute.contents;
        if element(&mut parts, NAME)? != MESSAGE_DIGEST {
            return None;
        }
        element(&mut element(&mut parts, SET)?, OCTETS)
    })
}

impl SignerInfo<'_> {
    fn is_by(&self, certificate: &[u8], statement: &[u8]) -> bool {
        let Some(key) = key_of(certificate) else {
            return false;
        };
        let Some(attributes) = self.attributes else {
            return verify_plainly(key, self.hash, statement, self.signature);
        };
        let mut signed = attributes.to_vec();
        signed[0] = SET;
        told_digest(attributes) == Some(&self.hash.of(&[statement])[..])
            && verify_plainly(key, self.hash, &signed, self.signature)
    }
}

fn signer(bytes: &[u8], statement: &[u8]) -> Result<Signer> {
    let message = message(bytes).ok_or(Error::Broken("signature"))?;
    let found = message.signers.iter().find_map(|signer| {
        let mut certificates = message.certificates.iter();
        certificates.find(|certificate| signer.is_by(certificate, statement))
    });
    Ok(Signer {
        certificate: found.ok_or(Error::Signature)?.to_vec(),
        scheme: SCHEME,
    })
}

/// Checks a package that is signed like an archive of Java, file by file.
pub(crate) fn signers(archive: &mut Archive, is_trusted: bool) -> Result<Vec<Signer>> {
    let names: Vec<_> = archive
        .entries()
        .iter()
        .map(|entry| entry.name().to_owned())
        .collect();
    let manifest = read(archive, MANIFEST)?.ok_or(Error::Unsigned)?;
    let mut signers = Vec::new();
    for name in &names {
        let Some(stem) = name
            .strip_suffix(".SF")
            .filter(|name| name.starts_with(FOLDER))
        else {
            continue;
        };
        let block = ["RSA", "EC"].iter().map(|kind| format!("{stem}.{kind}"));
        let Some(block) = block.into_iter().find(|block| names.contains(block)) else {
            continue;
        };
        let statement = read(archive, name)?.unwrap_or_default();
        let block = read(archive, &block)?.unwrap_or_default();
        let head = sections(&statement).into_iter().next().unwrap_or_default();
        if head.contains_key(&STRIPPED.to_ascii_lowercase())
            || !is_told(&head, "-manifest", &manifest)
        {
            return Err(Error::Signature);
        }
        signers.push(signer(&block, &statement)?);
    }
    if signers.is_empty() {
        return Err(Error::Unsigned);
    }
    if !is_trusted {
        let sections = sections(&manifest);
        let told: HashMap<_, _> = sections
            .iter()
            .filter_map(|section| Some((section.get("name")?.as_str(), section)))
            .collect();
        for name in names
            .iter()
            .filter(|name| !name.starts_with(FOLDER) && !name.ends_with('/'))
        {
            let bytes = read(archive, name)?.unwrap_or_default();
            let is_whole = told
                .get(name.as_str())
                .is_some_and(|section| is_told(section, "", &bytes));
            if !is_whole {
                return Err(Error::Signature);
            }
        }
    }
    Ok(signers)
}
