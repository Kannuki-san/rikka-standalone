use std::collections::{BTreeMap, BTreeSet};

use rikka_android_interfaces::android::hardware::security::keymint::{
    KeyParameter, KeyParameterValue, SecurityLevel, Tag, TagType,
};
use sha2::{Digest as _, Sha256};

use crate::der::{BYTES, ENUMERATED, FALSE, NULL, SEQUENCE, explicit, number, set, value};
use crate::parameters::parameter;
use crate::store::{Value, keep};

const EXTENSION: [u8; 12] = [
    0x06, 0x0a, 0x2b, 0x06, 0x01, 0x04, 0x01, 0xd6, 0x79, 0x02, 0x01, 0x11,
];
const VERSION: u64 = 400;
const TYPE_AT: u32 = 28;
const NUMBER_MASK: u32 = (1 << TYPE_AT) - 1;
const UNVERIFIED: u8 = 2;
const NO_KEY: [u8; 32] = [0; 32];
const ATTESTED: [Tag; 16] = [
    Tag::PURPOSE,
    Tag::ALGORITHM,
    Tag::KEY_SIZE,
    Tag::BLOCK_MODE,
    Tag::DIGEST,
    Tag::PADDING,
    Tag::EC_CURVE,
    Tag::RSA_PUBLIC_EXPONENT,
    Tag::RSA_OAEP_MGF_DIGEST,
    Tag::NO_AUTH_REQUIRED,
    Tag::CREATION_DATETIME,
    Tag::ORIGIN,
    Tag::ROOT_OF_TRUST,
    Tag::OS_VERSION,
    Tag::OS_PATCHLEVEL,
    Tag::ATTESTATION_APPLICATION_ID,
];

/// The Android that keys are made on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Build {
    /// Its version as six digits, 170000 for Android 17.
    pub version: i32,
    /// Year and month of its security update, 202606 for June 2026.
    pub patch_level: i32,
}

/// An app that keys belong to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub package: String,
    pub version: i64,
    /// The certificates it is signed with, in DER.
    pub certificates: Vec<Vec<u8>>,
}

/// What a store has to know of the system around it to vouch for keys.
pub trait Platform: std::fmt::Debug + Send + Sync + 'static {
    fn build(&self) -> Build;

    /// The apps that run as a user.
    fn owners(&self, user: u32) -> Vec<Owner>;
}

fn applications(owners: &[Owner]) -> Vec<u8> {
    let bytes = |bytes: &[u8]| value(BYTES, &[bytes]);
    let packages = owners.iter().map(|owner| {
        let version = number(owner.version as u64);
        value(SEQUENCE, &[&bytes(owner.package.as_bytes()), &version])
    });
    let certificates = owners.iter().flat_map(|owner| &owner.certificates);
    let digests = certificates.map(|certificate| bytes(&Sha256::digest(certificate)));
    value(
        SEQUENCE,
        &[&set(&packages.collect()), &set(&digests.collect())],
    )
}

fn root_of_trust() -> Vec<u8> {
    value(
        SEQUENCE,
        &[
            &value(BYTES, &[&NO_KEY]),
            &FALSE,
            &value(ENUMERATED, &[&[UNVERIFIED]]),
            &value(BYTES, &[&NO_KEY]),
        ],
    )
}

#[derive(Default)]
struct Authorizations(BTreeMap<u32, Authorization>);

enum Authorization {
    One(Vec<u8>),
    Several(BTreeSet<Vec<u8>>),
}

impl Authorizations {
    fn add(&mut self, parameter: &KeyParameter) {
        if !ATTESTED.contains(&parameter.tag) {
            return;
        }
        let Some(kept) = keep(parameter) else {
            return;
        };
        let tag = parameter.tag.0 as u32;
        let kind = TagType((tag & !NUMBER_MASK) as i32);
        let tag = tag & NUMBER_MASK;
        let written = match kept.2 {
            Value::Bytes(bytes) if parameter.tag == Tag::ROOT_OF_TRUST => bytes,
            Value::Bytes(bytes) => value(BYTES, &[&bytes]),
            Value::Number(_) if kind == TagType::BOOL => NULL.to_vec(),
            Value::Number(held) if [TagType::ULONG, TagType::DATE].contains(&kind) => {
                number(held as u64)
            }
            Value::Number(held) => number((held as u32).into()),
        };
        if kind != TagType::ENUM_REP {
            self.0.insert(tag, Authorization::One(written));
            return;
        }
        let several = self
            .0
            .entry(tag)
            .or_insert_with(|| Authorization::Several(BTreeSet::new()));
        if let Authorization::Several(several) = several {
            several.insert(written);
        }
    }

    fn write(&self) -> Vec<u8> {
        let fields = self.0.iter().map(|(tag, authorization)| {
            let written = match authorization {
                Authorization::One(written) => written.clone(),
                Authorization::Several(several) => set(several),
            };
            explicit(*tag, &written)
        });
        value(SEQUENCE, &[&fields.flatten().collect::<Vec<_>>()])
    }
}

pub(crate) fn attestation(
    challenge: &[u8],
    parameters: &[KeyParameter],
    build: Build,
    owners: &[Owner],
) -> Vec<u8> {
    let stated = [
        (Tag::OS_VERSION, KeyParameterValue::Integer(build.version)),
        (
            Tag::OS_PATCHLEVEL,
            KeyParameterValue::Integer(build.patch_level),
        ),
        (
            Tag::ATTESTATION_APPLICATION_ID,
            KeyParameterValue::Blob(Some(applications(owners))),
        ),
        (
            Tag::ROOT_OF_TRUST,
            KeyParameterValue::Blob(Some(root_of_trust())),
        ),
    ];
    let stated = stated.map(parameter);
    let mut by_software = Authorizations::default();
    parameters
        .iter()
        .chain(&stated)
        .for_each(|parameter| by_software.add(parameter));
    let level = value(ENUMERATED, &[&[SecurityLevel::SOFTWARE.0 as u8]]);
    let description = value(
        SEQUENCE,
        &[
            &number(VERSION),
            &level,
            &number(VERSION),
            &level,
            &value(BYTES, &[challenge]),
            &value(BYTES, &[]),
            &by_software.write(),
            &Authorizations::default().write(),
        ],
    );
    value(SEQUENCE, &[&EXTENSION, &value(BYTES, &[&description])])
}
