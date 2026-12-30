use std::fs;
use std::path::PathBuf;

use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{DerSignature, SigningKey};
use p256::pkcs8::EncodePublicKey as _;
use rikka_android_package::{Error, Package, Predecessor, Signer};
use rikka_archive::{ArchiveWriter, CreateOptions, Format};
use sha2::{Digest as _, Sha256};

use crate::{PROBE, open, phone};

const THIRD: u32 = 0xf053_68c0;
const THIRD_FOR_NEWER: u32 = 0x1b93_ad61;
const ROTATION: u32 = 0x3ba0_6f8c;
const ECDSA: u32 = 0x0201;
const CAPABILITIES: u32 = 0b10111;
const END_LEN: usize = 22;
const DIRECTORY_AT: usize = 16;

struct Identity(SigningKey);

impl Identity {
    fn new(seed: u8) -> Self {
        Self(SigningKey::from_slice(&[seed; 32]).unwrap())
    }

    fn key(&self) -> Vec<u8> {
        let key = self.0.verifying_key().to_public_key_der().unwrap();
        key.as_bytes().to_vec()
    }

    fn certificate(&self) -> Vec<u8> {
        let nothing = [0x30, 0].repeat(4);
        let contents = [&[2, 1, 1], &nothing[..], &self.key()].concat();
        sequence(&sequence(&contents))
    }

    fn sign(&self, data: &[u8]) -> Vec<u8> {
        let signature: DerSignature = self.0.sign(data);
        signature.as_bytes().to_vec()
    }
}

fn sequence(contents: &[u8]) -> Vec<u8> {
    [&[0x30, 0x81, contents.len() as u8], contents].concat()
}

fn field(contents: &[u8]) -> Vec<u8> {
    [&(contents.len() as u32).to_le_bytes(), contents].concat()
}

fn number(number: u32) -> [u8; 4] {
    number.to_le_bytes()
}

fn rotation(steps: &[(&Identity, &Identity)]) -> Vec<u8> {
    let steps = steps.iter().flat_map(|(identity, by)| {
        let signed = [field(&identity.certificate()), number(ECDSA).to_vec()].concat();
        let signature = field(&by.sign(&signed));
        let capabilities = number(CAPABILITIES);
        let step = [
            &field(&signed)[..],
            &capabilities,
            &number(ECDSA),
            &signature,
        ]
        .concat();
        field(&step)
    });
    let steps: Vec<u8> = steps.collect();
    [&number(ROTATION)[..], &number(1), &steps].concat()
}

struct Signing<'a> {
    kind: u32,
    since: u32,
    by: &'a Identity,
    rotation: Vec<u8>,
}

fn signed(contents: &[u8], digest: &[u8], signing: &Signing<'_>) -> Vec<u8> {
    let versions = [number(signing.since), number(u32::MAX >> 1)].concat();
    let digest = [&number(ECDSA)[..], &field(digest)].concat();
    let attributes = match signing.rotation.is_empty() {
        true => Vec::new(),
        false => field(&signing.rotation),
    };
    let data = [
        field(&field(&digest)),
        field(&field(&signing.by.certificate())),
        versions.clone(),
        field(&attributes),
    ]
    .concat();
    let signature = [&number(ECDSA)[..], &field(&signing.by.sign(&data))].concat();
    let signer = [
        field(&data),
        versions,
        field(&field(&signature)),
        field(&signing.by.key()),
    ]
    .concat();
    let value = field(&field(&signer));
    let pair = [&number(signing.kind)[..], &value].concat();
    [contents, &(pair.len() as u64).to_le_bytes(), &pair].concat()
}

fn package(signings: &[Signing<'_>]) -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("signed.apk");
    let manifest = open(PROBE).read("AndroidManifest.xml").unwrap().unwrap();
    let mut archive = ArchiveWriter::create_as(&file, Format::Zip, CreateOptions::new()).unwrap();
    archive.add_bytes("AndroidManifest.xml", &manifest).unwrap();
    archive.finish().unwrap();

    let bytes = fs::read(&file).unwrap();
    let (rest, end) = bytes.split_at(bytes.len() - END_LEN);
    let place = end[DIRECTORY_AT..].first_chunk().unwrap();
    let place = u32::from_le_bytes(*place) as usize;
    let (entries, directory) = rest.split_at(place);
    let chunks = [entries, directory, end].map(|chunk| {
        let len = number(chunk.len() as u32);
        Sha256::digest([&[0xa5], &len[..], chunk].concat())
    });
    let digest = Sha256::digest([&[0x5a], &number(3)[..], &chunks.concat()].concat());

    let pairs = signings.iter().fold(Vec::new(), |pairs, signing| {
        signed(&pairs, &digest, signing)
    });
    let len = (pairs.len() as u64 + 24).to_le_bytes();
    let block = [&len[..], &pairs, &len, b"APK Sig Block 42"].concat();
    let mut end = end.to_vec();
    let moved = number((place + block.len()) as u32);
    end[DIRECTORY_AT..DIRECTORY_AT + 4].copy_from_slice(&moved);
    fs::write(&file, [entries, &block, directory, &end].concat()).unwrap();
    (folder, file)
}

fn verified(signings: &[Signing<'_>]) -> Result<Vec<Signer>, Error> {
    let (_folder, file) = package(signings);
    Package::open(&file, &phone())?.verify()
}

#[test]
fn a_signer_tells_whom_it_took_over_from() {
    let [first, second, third] = [1, 2, 3].map(Identity::new);
    let steps = [(&first, &first), (&second, &first), (&third, &second)];
    let signers = verified(&[Signing {
        kind: THIRD,
        since: 28,
        by: &third,
        rotation: rotation(&steps),
    }]);
    let expected = Signer {
        certificate: third.certificate(),
        scheme: 3,
        past: [&first, &second]
            .map(|identity| Predecessor {
                certificate: identity.certificate(),
                capabilities: CAPABILITIES,
            })
            .into(),
    };
    assert_eq!(signers.unwrap(), [expected]);
}

#[test]
fn newer_androids_see_the_signer_meant_for_them() {
    let [first, second] = [1, 2].map(Identity::new);
    let signer_since = |since| {
        let old = Signing {
            kind: THIRD,
            since: 28,
            by: &first,
            rotation: Vec::new(),
        };
        let new = Signing {
            kind: THIRD_FOR_NEWER,
            since,
            by: &second,
            rotation: rotation(&[(&first, &first), (&second, &first)]),
        };
        let signers = verified(&[old, new]).unwrap();
        signers[0].certificate.clone()
    };
    assert_eq!(signer_since(33), second.certificate());
    assert_eq!(signer_since(99), first.certificate());
}

#[test]
fn nobody_takes_over_without_consent() {
    let [first, second, thief] = [1, 2, 9].map(Identity::new);
    let cases = [
        (
            "signed by the thief",
            rotation(&[(&first, &first), (&thief, &thief)]),
        ),
        (
            "for somebody else",
            rotation(&[(&first, &first), (&second, &first)]),
        ),
    ];
    for (case, rotation) in cases {
        let signers = verified(&[Signing {
            kind: THIRD,
            since: 28,
            by: &thief,
            rotation,
        }]);
        assert!(matches!(signers, Err(Error::Signature)), "{case}");
    }
}
