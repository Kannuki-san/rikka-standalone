use std::fs;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha1::{Digest as _, Sha1};

use crate::installation::Setting;

const BUNDLES: [&str; 3] = [
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/cert.pem",
];
const STORE: &str =
    "\\REGISTRY\\MACHINE\\SOFTWARE\\Microsoft\\SystemCertificates\\AuthRoot\\Certificates";

fn certificates(bundle: &str) -> impl Iterator<Item = Vec<u8>> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    bundle.split(BEGIN).skip(1).filter_map(|part| {
        let (body, _) = part.split_once(END)?;
        let body = body.split_ascii_whitespace().collect::<String>();
        STANDARD.decode(body).ok()
    })
}

fn property(kind: u32, value: &[u8]) -> Vec<u8> {
    const ENCODING: u32 = 1;
    let len = value.len() as u32;
    let mut bytes = Vec::with_capacity(12 + value.len());
    for number in [kind, ENCODING, len] {
        bytes.extend(number.to_le_bytes());
    }
    bytes.extend(value);
    bytes
}

fn setting(certificate: &[u8]) -> Setting {
    const HASH: u32 = 3;
    const CERTIFICATE: u32 = 32;
    const BINARY: u32 = 3;
    let hash = Sha1::digest(certificate);
    let name = hash
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<String>();
    let blob = [property(HASH, &hash), property(CERTIFICATE, certificate)].concat();
    (format!("{STORE}\\{name}"), "Blob".to_owned(), BINARY, blob)
}

pub(crate) fn settings() -> Vec<Setting> {
    let bundle = BUNDLES
        .iter()
        .find_map(|path| fs::read_to_string(path).ok())
        .unwrap_or_default();
    certificates(&bundle)
        .map(|certificate| setting(&certificate))
        .collect()
}
