use std::sync::OnceLock;

use rand::rngs::SysRng;
use rikka_nt_signature::Roots;
use rsa::traits::PublicKeyParts;
use rsa::{Pkcs1v15Sign, PrivateKey};
use sha2::{Digest, Sha256};

pub(crate) const NAME: &str = "Signer of Tests";
const ROOT_NAME: &str = "Root of Tests";
const KEY_BITS: usize = 2048;

const SEQUENCE: u8 = 0x30;
const SET: u8 = 0x31;
const INTEGER: u8 = 2;
const OCTETS: u8 = 4;
const OBJECT: u8 = 6;

const SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const SHA256_WITH_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
const SIGNED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02];
const DIGEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x04];
const OF_FILE: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x04];
const CATALOG: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0a, 0x01];
const HARDWARE: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0a, 0x03, 0x05];
const MAIL: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x04];

#[derive(Clone, Copy)]
pub(crate) enum Purpose {
    Hardware,
    Mail,
}

fn element(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let len = body.len();
    let mut whole = vec![tag];
    if len < 0x80 {
        whole.push(len as u8);
    } else {
        whole.extend([0x82, (len >> 8) as u8, len as u8]);
    }
    whole.extend(body);
    whole
}

fn sequence(parts: &[&[u8]]) -> Vec<u8> {
    element(SEQUENCE, parts)
}

fn algorithm(name: &[u8]) -> Vec<u8> {
    sequence(&[&element(OBJECT, &[name]), &[5, 0]])
}

fn person(name: &str) -> Vec<u8> {
    let kind = element(OBJECT, &[&[0x55, 0x04, 0x03]]);
    let text = element(0x0c, &[name.as_bytes()]);
    sequence(&[&element(SET, &[&sequence(&[&kind, &text])])])
}

fn sign(key: &PrivateKey, bytes: &[u8]) -> Vec<u8> {
    let digest = Sha256::digest(bytes);
    key.sign(Pkcs1v15Sign::new::<Sha256>(), &digest)
        .expect("a signature")
}

fn certificate(
    serial: u8,
    name: &str,
    key: &PrivateKey,
    issuer: &PrivateKey,
    use_: &[u8],
) -> Vec<u8> {
    let number = |bytes: &[u8]| element(INTEGER, &[&[0], bytes]);
    let public = key.to_public_key();
    let numbers = sequence(&[
        &number(&public.n().to_be_bytes()),
        &number(&public.e().to_be_bytes()),
    ]);
    let key = sequence(&[&algorithm(RSA), &element(3, &[&[0], &numbers])]);
    let purposes = sequence(&[&element(OBJECT, &[use_])]);
    let extension = sequence(&[
        &element(OBJECT, &[&[0x55, 0x1d, 0x25]]),
        &element(OCTETS, &[&purposes]),
    ]);
    let times = [&b"260101000000Z"[..], b"360101000000Z"].map(|time| element(0x17, &[time]));
    let signed = sequence(&[
        &element(0xa0, &[&element(INTEGER, &[&[2]])]),
        &element(INTEGER, &[&[serial]]),
        &algorithm(SHA256_WITH_RSA),
        &person(ROOT_NAME),
        &sequence(&[&times[0], &times[1]]),
        &person(name),
        &key,
        &element(0xa3, &[&sequence(&[&extension])]),
    ]);
    let signature = sign(issuer, &signed);
    sequence(&[
        &signed,
        &algorithm(SHA256_WITH_RSA),
        &element(3, &[&[0], &signature]),
    ])
}

pub(crate) struct Authority {
    root: &'static PrivateKey,
    signer: &'static PrivateKey,
}

fn keys() -> &'static [PrivateKey; 2] {
    static KEYS: OnceLock<[PrivateKey; 2]> = OnceLock::new();
    KEYS.get_or_init(|| {
        std::array::from_fn(|_| PrivateKey::new(&mut SysRng, KEY_BITS).expect("a key"))
    })
}

fn digest_of(file: &[u8]) -> Vec<u8> {
    let headers = 0x40;
    let (checksum, entry) = (headers + 0x58, headers + 0xa8);
    let mut whole = Sha256::new();
    whole.update(&file[..checksum]);
    whole.update(&file[checksum + 4..entry]);
    whole.update(&file[entry + 8..]);
    whole.finalize().to_vec()
}

impl Authority {
    pub(crate) fn new() -> Self {
        let [root, signer] = keys();
        Self { root, signer }
    }

    pub(crate) fn roots(&self) -> Roots {
        Roots::single(certificate(1, ROOT_NAME, self.root, self.root, HARDWARE))
    }

    fn message(&self, kind: &[u8], content: &[u8], use_: &[u8]) -> Vec<u8> {
        let certificate = certificate(2, NAME, self.signer, self.root, use_);
        let digest = element(OCTETS, &[&Sha256::digest(content)]);
        let attribute = sequence(&[&element(OBJECT, &[DIGEST]), &element(SET, &[&digest])]);
        let signature = sign(self.signer, &element(SET, &[&attribute]));
        let who = sequence(&[&person(ROOT_NAME), &element(INTEGER, &[&[2]])]);
        let signer = sequence(&[
            &element(INTEGER, &[&[1]]),
            &who,
            &algorithm(SHA256),
            &element(0xa0, &[&attribute]),
            &algorithm(RSA),
            &element(OCTETS, &[&signature]),
        ]);
        let content = element(0xa0, &[&sequence(&[content])]);
        let data = sequence(&[
            &element(INTEGER, &[&[1]]),
            &element(SET, &[&algorithm(SHA256)]),
            &sequence(&[&element(OBJECT, &[kind]), &content]),
            &element(0xa0, &[&certificate]),
            &element(SET, &[&signer]),
        ]);
        sequence(&[&element(OBJECT, &[SIGNED_DATA]), &element(0xa0, &[&data])])
    }

    pub(crate) fn sign(&self, file: &[u8], purpose: Purpose) -> Vec<u8> {
        let told = sequence(&[&algorithm(SHA256), &element(OCTETS, &[&digest_of(file)])]);
        let content = [sequence(&[]), told].concat();
        let use_ = match purpose {
            Purpose::Hardware => HARDWARE,
            Purpose::Mail => MAIL,
        };
        let message = self.message(OF_FILE, &content, use_);
        let len = (message.len() + 8) as u32;
        let mut signed = file.to_vec();
        let entry = 0x40 + 0xa8;
        signed[entry..entry + 4].copy_from_slice(&(file.len() as u32).to_le_bytes());
        signed[entry + 4..entry + 8].copy_from_slice(&len.to_le_bytes());
        signed.extend(len.to_le_bytes());
        signed.extend([0, 2, 2, 0]);
        signed.extend(message);
        signed
    }

    pub(crate) fn list(&self, file: &[u8]) -> Vec<u8> {
        let digest = element(OCTETS, &[&digest_of(file)]);
        let entry = sequence(&[&element(OCTETS, &[b"tag"]), &element(SET, &[&digest])]);
        let content = sequence(&[&entry]);
        self.message(CATALOG, &content, HARDWARE)
    }
}

pub(crate) fn program(contents: &[u8]) -> Vec<u8> {
    let headers = 0x40;
    let mut file = vec![0; 0x200];
    file[..2].copy_from_slice(b"MZ");
    file[0x3c] = headers as u8;
    file[headers..headers + 4].copy_from_slice(b"PE\0\0");
    file[headers + 0x18..headers + 0x1a].copy_from_slice(&[0x0b, 0x02]);
    file.extend(contents);
    file.resize(file.len().next_multiple_of(8), 0);
    file
}
