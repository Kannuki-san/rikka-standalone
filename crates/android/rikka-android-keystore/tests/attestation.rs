use p256::ecdsa::signature::hazmat::PrehashVerifier as _;
use p256::pkcs8::DecodePublicKey as _;
use rikka_android_binder::Result;
use rikka_android_interfaces::android::hardware::security::keymint::{
    Algorithm, Digest, KeyParameter, KeyParameterValue, KeyPurpose, SecurityLevel, Tag,
};
use rikka_android_interfaces::android::system::keystore2::{IKeystoreServiceProxy, KeyMetadata};
use sha2::Digest as _;
use x509_cert::Certificate;
use x509_cert::der::asn1::OctetString;
use x509_cert::der::oid::ObjectIdentifier;
use x509_cert::der::{Decode as _, Encode as _};

use crate::{code, digest, kind, make, makers, meant_for, named, service, wish};

const EXTENSION: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.4.1.11129.2.1.17");
const HEAD: &str = "020201900a0100020201900a010004056e6f6e63650400";

fn challenge(challenge: &[u8]) -> KeyParameter {
    let challenge = KeyParameterValue::Blob(Some(challenge.to_vec()));
    wish(Tag::ATTESTATION_CHALLENGE, challenge)
}

fn signing() -> Vec<Vec<KeyParameter>> {
    vec![
        kind(Algorithm::EC, 256),
        meant_for(&[KeyPurpose::SIGN]),
        vec![digest(Digest::SHA_2_256)],
    ]
}

pub(crate) fn attested(
    service: &IKeystoreServiceProxy,
    alias: &str,
    nonce: &[u8],
) -> Result<KeyMetadata> {
    make(
        service,
        alias,
        [signing(), vec![vec![challenge(nonce)]]].concat(),
    )
}

fn parsed(certificate: Option<&Vec<u8>>) -> Certificate {
    Certificate::from_der(certificate.unwrap()).unwrap()
}

fn assert_issued(certificate: &Certificate, issuer: &Certificate) {
    let vouched = certificate.tbs_certificate();
    assert_eq!(vouched.issuer(), issuer.tbs_certificate().subject());
    let key = issuer.tbs_certificate().subject_public_key_info();
    let key = p256::ecdsa::VerifyingKey::from_public_key_der(&key.to_der().unwrap()).unwrap();
    let signature = certificate.signature().raw_bytes();
    let signature = p256::ecdsa::DerSignature::try_from(signature).unwrap();
    let digest = sha2::Sha256::digest(vouched.to_der().unwrap());
    key.verify_prehash(&digest, &signature).unwrap();
}

fn description(certificate: &Certificate) -> Option<Vec<u8>> {
    let mut extensions = certificate.tbs_certificate().extensions()?.iter();
    let found = extensions.find(|extension| extension.extn_id == EXTENSION)?;
    let held: &OctetString = &found.extn_value;
    Some(held.as_bytes().to_vec())
}

fn holds(description: &[u8], part: &[u8]) -> bool {
    description.windows(part.len()).any(|found| found == part)
}

#[test]
fn a_challenged_key_is_vouched_for_as_kept_by_software() {
    let folder = tempfile::tempdir().unwrap();
    let service = service(folder.path());
    let made = attested(&service, "me", b"nonce").unwrap();
    assert_eq!(made.key_security_level, SecurityLevel::SOFTWARE);
    let own = parsed(made.certificate.as_ref());
    let root = parsed(made.certificate_chain.as_ref());
    assert_issued(&own, &root);
    assert_issued(&root, &root);

    let description = description(&own).unwrap();
    let hex: String = description
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert!(hex.contains(HEAD), "{hex}");
    assert!(hex.ends_with("3000"), "nothing is enforced by hardware");
    let parts: [(&str, &[u8]); 6] = [
        ("purpose", &[0xa1, 5, 0x31, 3, 2, 1, 2]),
        ("size", &[0xa3, 4, 2, 2, 1, 0]),
        ("curve", &[0xaa, 3, 2, 1, 1]),
        ("version", &[0xbf, 0x85, 0x41, 5, 2, 3, 2, 0x98, 0x10]),
        ("package", b"org.example"),
        ("signer", &sha2::Sha256::digest(b"certificate")),
    ];
    for (name, part) in parts {
        assert!(holds(&description, part), "{name} is missing in {hex}");
    }
    let unverified = [&[1, 1, 0, 0x0a, 1, 2, 4, 32][..], &[0; 32]].concat();
    assert!(holds(&description, &unverified), "{hex}");

    let other = attested(&service, "other", b"nonce").unwrap();
    assert_eq!(other.certificate_chain, made.certificate_chain);
}

#[test]
fn limits_nobody_enforces_are_not_vouched_for() {
    let folder = tempfile::tempdir().unwrap();
    let limits = vec![
        challenge(b"nonce"),
        wish(Tag::AUTH_TIMEOUT, KeyParameterValue::Integer(30)),
        wish(
            Tag::UNLOCKED_DEVICE_REQUIRED,
            KeyParameterValue::BoolValue(true),
        ),
        wish(Tag::NO_AUTH_REQUIRED, KeyParameterValue::BoolValue(true)),
    ];
    let limited = [signing(), vec![limits]].concat();
    let made = make(&service(folder.path()), "me", limited).unwrap();
    let description = description(&parsed(made.certificate.as_ref())).unwrap();
    let is_stated = |tag: [u8; 3]| holds(&description, &tag);
    assert!(is_stated([0xbf, 0x83, 0x77]), "no authentication needed");
    assert!(!is_stated([0xbf, 0x83, 0x79]), "authentication for a time");
    assert!(!is_stated([0xbf, 0x83, 0x7d]), "only while unlocked");
}

#[test]
fn keys_nobody_challenged_carry_no_attestation() {
    let folder = tempfile::tempdir().unwrap();
    let made = make(&service(folder.path()), "me", signing()).unwrap();
    let own = parsed(made.certificate.as_ref());
    assert_issued(&own, &own);
    assert_eq!(description(&own), None);
    assert_eq!(made.certificate_chain, None);
}

#[test]
fn apps_vouch_with_their_own_attestation_key() {
    let folder = tempfile::tempdir().unwrap();
    let service = service(folder.path());
    let voucher = vec![
        kind(Algorithm::EC, 256),
        meant_for(&[KeyPurpose::ATTEST_KEY]),
        vec![digest(Digest::SHA_2_256)],
    ];
    let voucher = make(&service, "voucher", voucher).unwrap();
    make(&service, "plain", signing()).unwrap();

    let vouched = |by: &str, extra: Vec<KeyParameter>| {
        let parameters = [signing().concat(), extra].concat();
        makers(&service).generate_key(&named("me"), &named(by), &parameters, &0, &None)
    };
    let made = vouched("voucher", vec![challenge(b"nonce")])
        .unwrap()
        .unwrap();
    let own = parsed(made.certificate.as_ref());
    assert_issued(&own, &parsed(voucher.certificate.as_ref()));
    assert!(description(&own).is_some());
    assert_eq!(made.certificate_chain, None);

    let refusals = [
        ("plain", vec![challenge(b"nonce")], -3),
        ("missing", vec![challenge(b"nonce")], 7),
        ("voucher", Vec::new(), -63),
    ];
    for (by, extra, reason) in refusals {
        assert_eq!(code(&vouched(by, extra).unwrap_err()), reason, "{by}");
    }
}

#[test]
fn what_nobody_can_vouch_for_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let service = service(folder.path());
    let brand = wish(
        Tag::ATTESTATION_ID_BRAND,
        KeyParameterValue::Blob(Some(b"google".to_vec())),
    );
    let unique = wish(Tag::INCLUDE_UNIQUE_ID, KeyParameterValue::BoolValue(true));
    let cases = [
        (vec![challenge(b"nonce"), brand], -66),
        (vec![challenge(b"nonce"), unique], 6),
        (vec![challenge(&[0; 129])], -21),
    ];
    for (extra, reason) in cases {
        let made = make(&service, "me", [signing(), vec![extra]].concat());
        assert_eq!(code(&made.unwrap_err()), reason);
    }
}
