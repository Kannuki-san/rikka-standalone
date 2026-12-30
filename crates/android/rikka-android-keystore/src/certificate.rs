use rikka_android_interfaces::android::hardware::security::keymint::{KeyPurpose, PaddingMode};
use x509_cert::der::{Decode as _, Encode as _};

use crate::der::{
    BITS, BYTES, INTEGER, LONG_TIME, SEQUENCE, SET, TRUE, UTC_TIME, UTF8_TEXT, explicit, number,
    value,
};
use crate::digest::Hash;
use crate::error::{Refusal, Result};
use crate::material::Material;
use crate::operation::sign;
use crate::parameters::{Parameters, tag};

const THIRD_VERSION: u64 = 2;
const VERSION: u32 = 0;
const EXTENSIONS: u32 = 3;
const ECDSA_WITH_SHA256: [u8; 12] = [
    0x30, 0x0a, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02,
];
const RSA_WITH_SHA256: [u8; 15] = [
    0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b, 0x05, 0x00,
];
const USUAL_SUBJECT: &str = "Android Keystore Key";
const COMMON_NAME: [u8; 5] = [0x06, 0x03, 0x55, 0x04, 0x03];
const KEY_USAGE: [u8; 5] = [0x06, 0x03, 0x55, 0x1d, 0x0f];
const BASIC_CONSTRAINTS: [u8; 5] = [0x06, 0x03, 0x55, 0x1d, 0x13];
const USAGES: [(KeyPurpose, u8); 4] = [
    (KeyPurpose::SIGN, 0x80),
    (KeyPurpose::DECRYPT, 0x30),
    (KeyPurpose::AGREE_KEY, 0x08),
    (KeyPurpose::ATTEST_KEY, 0x04),
];
pub(crate) const NEVER: i64 = 253_402_300_799_000;
const FIRST_LONG_YEAR: i64 = 2050;

#[derive(Debug)]
pub(crate) struct Issuer {
    key: Material,
    name: Vec<u8>,
}

impl Issuer {
    pub(crate) fn new(key: Material, certificate: &[u8]) -> Result<Self> {
        let name = x509_cert::Certificate::from_der(certificate)
            .and_then(|certificate| certificate.tbs_certificate().subject().to_der());
        Ok(Self {
            key,
            name: name.map_err(|_| Refusal::InvalidKey)?,
        })
    }
}

fn date(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day_of_year - (153 * shifted + 2) / 5 + 1)
}

fn time(milliseconds: i64) -> Vec<u8> {
    let seconds = milliseconds.clamp(0, NEVER) / 1000;
    let (year, month, day) = date(seconds / 86400);
    let clock = seconds % 86400;
    let (hour, minute, second) = (clock / 3600, clock / 60 % 60, clock % 60);
    let rest = format!("{month:02}{day:02}{hour:02}{minute:02}{second:02}Z");
    match year < FIRST_LONG_YEAR {
        true => value(UTC_TIME, &[format!("{:02}{rest}", year % 100).as_bytes()]),
        false => value(LONG_TIME, &[format!("{year}{rest}").as_bytes()]),
    }
}

pub(crate) fn named(name: &str) -> Vec<u8> {
    let name = value(UTF8_TEXT, &[name.as_bytes()]);
    let pair = value(SEQUENCE, &[&COMMON_NAME, &name]);
    value(SEQUENCE, &[&value(SET, &[&pair])])
}

fn algorithm(key: &Material) -> &'static [u8] {
    match key {
        Material::Rsa(_) => &RSA_WITH_SHA256,
        _ => &ECDSA_WITH_SHA256,
    }
}

fn usage(parameters: Parameters<'_>) -> Option<Vec<u8>> {
    let meant = USAGES
        .iter()
        .filter(|(purpose, _)| parameters.has_purpose(*purpose));
    let bits = meant.fold(0, |bits, (_, bit)| bits | bit);
    let unused = u8::try_from(bits.trailing_zeros()).ok()?;
    let usage = value(BYTES, &[&value(BITS, &[&[unused, bits]])]);
    (bits != 0).then(|| value(SEQUENCE, &[&KEY_USAGE, &TRUE, &usage]))
}

fn vouches() -> Vec<u8> {
    let constraints = value(BYTES, &[&value(SEQUENCE, &[&TRUE])]);
    value(SEQUENCE, &[&BASIC_CONSTRAINTS, &TRUE, &constraints])
}

pub(crate) fn certificate(
    material: &Material,
    parameters: Parameters<'_>,
    issuer: Option<&Issuer>,
    attestation: Option<Vec<u8>>,
) -> Result<Option<Vec<u8>>> {
    let Some(public) = material.public()? else {
        return Ok(None);
    };
    let is_attesting = parameters.has_purpose(KeyPurpose::ATTEST_KEY);
    let subject = match parameters.bytes(tag::CERTIFICATE_SUBJECT) {
        Some(subject) => subject.to_vec(),
        None => named(USUAL_SUBJECT),
    };
    let serial = parameters.bytes(tag::CERTIFICATE_SERIAL).unwrap_or(&[1]);
    let from = parameters.number(tag::CERTIFICATE_NOT_BEFORE).unwrap_or(0);
    let until = parameters
        .number(tag::CERTIFICATE_NOT_AFTER)
        .unwrap_or(NEVER);
    let extensions = usage(parameters)
        .into_iter()
        .chain(is_attesting.then(vouches))
        .chain(attestation);
    let extensions: Vec<u8> = extensions.flatten().collect();
    let extensions = match extensions.is_empty() {
        true => Vec::new(),
        false => explicit(EXTENSIONS, &value(SEQUENCE, &[&extensions])),
    };
    let signer = issuer.map_or(material, |issuer| &issuer.key);
    let algorithm = algorithm(signer);
    let contents = value(
        SEQUENCE,
        &[
            &explicit(VERSION, &number(THIRD_VERSION)),
            &value(INTEGER, &[serial]),
            algorithm,
            issuer.map_or(&subject, |issuer| &issuer.name),
            &value(SEQUENCE, &[&time(from), &time(until)]),
            &subject,
            &public,
            &extensions,
        ],
    );
    let can_sign = issuer.is_some() || is_attesting || parameters.has_purpose(KeyPurpose::SIGN);
    let signature = match can_sign {
        true => sign(
            signer,
            Hash::Sha256,
            PaddingMode::RSA_PKCS1_1_5_SIGN,
            &contents,
        )?,
        false => vec![0],
    };
    let signature = value(BITS, &[&[0], &signature]);
    Ok(Some(value(SEQUENCE, &[&contents, algorithm, &signature])))
}
