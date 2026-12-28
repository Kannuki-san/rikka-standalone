use rikka_android_interfaces::android::hardware::security::keymint::PaddingMode;

use crate::digest::Hash;
use crate::error::Result;
use crate::material::Material;
use crate::operation::sign;
use crate::parameters::{Parameters, tag};

const INTEGER: u8 = 0x02;
const BITS: u8 = 0x03;
const SEQUENCE: u8 = 0x30;
const VERSION: u8 = 0xa0;
const UTC_TIME: u8 = 0x17;
const LONG_TIME: u8 = 0x18;
/// `ecdsa-with-SHA256` and `sha256WithRSAEncryption`, as whole algorithms.
const ECDSA_WITH_SHA256: [u8; 12] = [
    0x30, 0x0a, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02,
];
const RSA_WITH_SHA256: [u8; 15] = [
    0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b, 0x05, 0x00,
];
/// `CN=Android Keystore Key`, as keys of devices are called.
const USUAL_SUBJECT: &str = "Android Keystore Key";
const COMMON_NAME: [u8; 5] = [0x06, 0x03, 0x55, 0x04, 0x03];
const UTF8_TEXT: u8 = 0x0c;
const SET: u8 = 0x31;
/// The last day certificates can name, for keys that never expire.
const NEVER: i64 = 253_402_300_799_000;
const FIRST_LONG_YEAR: i64 = 2050;

/// Puts a value behind its kind and its length.
fn value(kind: u8, parts: &[&[u8]]) -> Vec<u8> {
    let len: usize = parts.iter().map(|part| part.len()).sum();
    let mut bytes = vec![kind];
    match len {
        0..0x80 => bytes.push(len as u8),
        _ => {
            let digits = len.to_be_bytes();
            let first = digits.iter().position(|digit| *digit != 0).unwrap_or(0);
            bytes.push(0x80 | (digits.len() - first) as u8);
            bytes.extend(&digits[first..]);
        }
    }
    parts.iter().for_each(|part| bytes.extend(*part));
    bytes
}

/// The date of a number of days since 1970.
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

/// A certificate in which a key vouches for itself. Keys that sign nothing have
/// one without a real signature, as only the public key in it matters.
pub(crate) fn certificate(
    material: &Material,
    parameters: Parameters<'_>,
    can_sign: bool,
) -> Result<Option<Vec<u8>>> {
    let Some(public) = material.public()? else {
        return Ok(None);
    };
    let algorithm: &[u8] = match material {
        Material::Rsa(_) => &RSA_WITH_SHA256,
        _ => &ECDSA_WITH_SHA256,
    };
    let subject = match parameters.bytes(tag::CERTIFICATE_SUBJECT) {
        Some(subject) => subject.to_vec(),
        None => {
            let name = value(UTF8_TEXT, &[USUAL_SUBJECT.as_bytes()]);
            let pair = value(SEQUENCE, &[&COMMON_NAME, &name]);
            value(SEQUENCE, &[&value(SET, &[&pair])])
        }
    };
    let serial = parameters.bytes(tag::CERTIFICATE_SERIAL).unwrap_or(&[1]);
    let from = parameters.number(tag::CERTIFICATE_NOT_BEFORE).unwrap_or(0);
    let until = parameters
        .number(tag::CERTIFICATE_NOT_AFTER)
        .unwrap_or(NEVER);
    let contents = value(
        SEQUENCE,
        &[
            &value(VERSION, &[&value(INTEGER, &[&[2]])]),
            &value(INTEGER, &[serial]),
            algorithm,
            &subject,
            &value(SEQUENCE, &[&time(from), &time(until)]),
            &subject,
            &public,
        ],
    );
    let signature = match can_sign {
        true => sign(
            material,
            Hash::Sha256,
            PaddingMode::RSA_PKCS1_1_5_SIGN,
            &contents,
        )?,
        false => vec![0],
    };
    let signature = value(BITS, &[&[0], &signature]);
    Ok(Some(value(SEQUENCE, &[&contents, algorithm, &signature])))
}
