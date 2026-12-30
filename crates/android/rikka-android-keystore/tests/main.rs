mod attestation;

use std::fs;
use std::path::Path;

use p256::ecdsa::signature::hazmat::PrehashVerifier as _;
use p256::pkcs8::{DecodePublicKey as _, EncodePublicKey as _};
use rikka_android_binder::{Caller, Error, Result};
use rikka_android_interfaces::android::hardware::security::keymint::{
    Algorithm, BlockMode, Digest, EcCurve, KeyParameter, KeyParameterValue, KeyPurpose,
    PaddingMode, SecurityLevel, Tag,
};
use rikka_android_interfaces::android::system::keystore2::{
    Domain, IKeystoreOperationProxy, IKeystoreSecurityLevelProxy, IKeystoreServiceProxy,
    KeyDescriptor, KeyMetadata,
};
use rikka_android_keystore::{Build, Keystore, Owner, Platform};
use sha2::Digest as _;
use x509_cert::der::{Decode as _, Encode as _};

const MESSAGE: &[u8] = b"what only the two of us should know";

#[derive(Debug)]
struct Phone;

impl Platform for Phone {
    fn build(&self) -> Build {
        Build {
            version: 170_000,
            patch_level: 202_606,
        }
    }

    fn owners(&self, _: u32) -> Vec<Owner> {
        vec![Owner {
            package: "org.example".to_owned(),
            version: 300,
            certificates: vec![b"certificate".to_vec()],
        }]
    }
}

fn service(folder: &Path) -> IKeystoreServiceProxy {
    IKeystoreServiceProxy(Keystore::new(folder).service(Phone))
}

fn named(alias: &str) -> Option<KeyDescriptor> {
    Some(KeyDescriptor {
        domain: Domain::APP,
        nspace: -1,
        alias: Some(alias.to_owned()),
        blob: None,
    })
}

fn wish(tag: Tag, value: KeyParameterValue) -> KeyParameter {
    KeyParameter {
        tag,
        value: Some(value),
    }
}

fn kind(algorithm: Algorithm, size: i32) -> Vec<KeyParameter> {
    vec![
        wish(Tag::ALGORITHM, KeyParameterValue::Algorithm(algorithm)),
        wish(Tag::KEY_SIZE, KeyParameterValue::Integer(size)),
    ]
}

fn meant_for(purposes: &[KeyPurpose]) -> Vec<KeyParameter> {
    let purposes = purposes.iter();
    purposes
        .map(|purpose| wish(Tag::PURPOSE, KeyParameterValue::KeyPurpose(*purpose)))
        .collect()
}

fn block(mode: BlockMode, padding: PaddingMode) -> Vec<KeyParameter> {
    vec![
        wish(Tag::BLOCK_MODE, KeyParameterValue::BlockMode(mode)),
        wish(Tag::PADDING, KeyParameterValue::PaddingMode(padding)),
    ]
}

fn digest(digest: Digest) -> KeyParameter {
    wish(Tag::DIGEST, KeyParameterValue::Digest(digest))
}

fn makers(service: &IKeystoreServiceProxy) -> IKeystoreSecurityLevelProxy {
    let level = service.get_security_level(&SecurityLevel::TRUSTED_ENVIRONMENT);
    IKeystoreSecurityLevelProxy(level.unwrap().unwrap())
}

fn make(
    service: &IKeystoreServiceProxy,
    alias: &str,
    parameters: Vec<Vec<KeyParameter>>,
) -> Result<KeyMetadata> {
    let parameters = parameters.concat();
    let made = makers(service).generate_key(&named(alias), &None, &parameters, &0, &None)?;
    Ok(made.unwrap())
}

struct Use {
    operation: IKeystoreOperationProxy,
    told: Vec<KeyParameter>,
}

fn begin(
    service: &IKeystoreServiceProxy,
    alias: &str,
    parameters: Vec<Vec<KeyParameter>>,
) -> Result<Use> {
    let begun = makers(service).create_operation(&named(alias), &parameters.concat(), &false)?;
    let begun = begun.unwrap();
    Ok(Use {
        operation: IKeystoreOperationProxy(begun.i_operation.unwrap()),
        told: begun
            .parameters
            .map_or_else(Vec::new, |told| told.key_parameter),
    })
}

fn code(error: &Error) -> i32 {
    match error {
        Error::Exception { code, .. } => *code,
        error => panic!("not refused by the store: {error:?}"),
    }
}

#[test]
fn what_a_cipher_hides_it_also_reveals() {
    let folder = tempfile::tempdir().unwrap();
    let service = service(folder.path());
    let modes = [
        (BlockMode::GCM, PaddingMode::NONE, MESSAGE),
        (BlockMode::CTR, PaddingMode::NONE, MESSAGE),
        (BlockMode::CBC, PaddingMode::PKCS7, MESSAGE),
        (BlockMode::CBC, PaddingMode::NONE, &MESSAGE[..32]),
        (BlockMode::ECB, PaddingMode::PKCS7, MESSAGE),
        (BlockMode::ECB, PaddingMode::PKCS7, &MESSAGE[..16]),
    ];
    let both = [KeyPurpose::ENCRYPT, KeyPurpose::DECRYPT];
    for size in [128, 256] {
        for (mode, padding, message) in modes {
            let wishes = || block(mode, padding);
            let made = vec![kind(Algorithm::AES, size), meant_for(&both), wishes()];
            assert_eq!(make(&service, "secret", made).unwrap().certificate, None);

            let hiding = vec![meant_for(&[KeyPurpose::ENCRYPT]), wishes()];
            let hiding = begin(&service, "secret", hiding).unwrap();
            let (first, rest) = message.split_at(5);
            let mut hidden = hiding.operation.update(&Some(first.to_vec())).unwrap();
            let last = hiding.operation.finish(&Some(rest.to_vec()), &None);
            hidden
                .get_or_insert_default()
                .extend(last.unwrap().unwrap_or_default());
            assert_ne!(hidden.as_deref(), Some(message));

            let revealing = vec![meant_for(&[KeyPurpose::DECRYPT]), wishes(), hiding.told];
            let revealing = begin(&service, "secret", revealing).unwrap();
            let clear = revealing.operation.finish(&hidden, &None).unwrap();
            assert_eq!(clear.as_deref(), Some(message), "{mode:?} with {size} bits");
        }
    }
}

#[test]
fn changed_messages_are_refused() {
    let folder = tempfile::tempdir().unwrap();
    let service = service(folder.path());
    let gcm = || block(BlockMode::GCM, PaddingMode::NONE);
    let both = meant_for(&[KeyPurpose::ENCRYPT, KeyPurpose::DECRYPT]);
    make(
        &service,
        "secret",
        vec![kind(Algorithm::AES, 256), both, gcm()],
    )
    .unwrap();

    let hiding = begin(
        &service,
        "secret",
        vec![meant_for(&[KeyPurpose::ENCRYPT]), gcm()],
    );
    let hiding = hiding.unwrap();
    hiding
        .operation
        .update_aad(&Some(b"to you".to_vec()))
        .unwrap();
    let hidden = hiding
        .operation
        .finish(&Some(MESSAGE.to_vec()), &None)
        .unwrap();

    let reveal = |associated: &[u8]| {
        let decrypt = meant_for(&[KeyPurpose::DECRYPT]);
        let revealing = begin(
            &service,
            "secret",
            vec![decrypt, gcm(), hiding.told.clone()],
        )?;
        revealing.operation.update_aad(&Some(associated.to_vec()))?;
        revealing.operation.finish(&hidden, &None)
    };
    assert_eq!(reveal(b"to you").unwrap().as_deref(), Some(MESSAGE));
    assert_eq!(code(&reveal(b"to me").unwrap_err()), -30);
}

#[test]
fn signatures_fit_the_certificate() {
    let folder = tempfile::tempdir().unwrap();
    let service = service(folder.path());
    let signing = || {
        vec![
            meant_for(&[KeyPurpose::SIGN]),
            vec![digest(Digest::SHA_2_256)],
        ]
    };
    let curve = vec![wish(
        Tag::EC_CURVE,
        KeyParameterValue::EcCurve(EcCurve::P_256),
    )];
    let made = [vec![kind(Algorithm::EC, 256), curve], signing()].concat();
    let made = make(&service, "me", made).unwrap();

    let certificate = made.certificate.unwrap();
    let certificate = x509_cert::Certificate::from_der(&certificate).unwrap();
    let known = certificate.tbs_certificate().subject_public_key_info();
    let known = p256::ecdsa::VerifyingKey::from_public_key_der(&known.to_der().unwrap()).unwrap();
    let vouched = certificate.tbs_certificate().to_der().unwrap();
    let vouching = certificate.signature().raw_bytes();
    let fits = |message: &[u8], signature: &[u8]| {
        let signature = p256::ecdsa::DerSignature::try_from(signature).unwrap();
        known.verify_prehash(&sha2::Sha256::digest(message), &signature)
    };
    fits(&vouched, vouching).unwrap();

    let signing = begin(&service, "me", signing()).unwrap();
    let signature = signing.operation.finish(&Some(MESSAGE.to_vec()), &None);
    fits(MESSAGE, &signature.unwrap().unwrap()).unwrap();
}

#[test]
fn rsa_keys_sign_and_reveal() {
    let folder = tempfile::tempdir().unwrap();
    let service = service(folder.path());
    let both = meant_for(&[KeyPurpose::SIGN, KeyPurpose::DECRYPT]);
    let made = make(&service, "me", vec![kind(Algorithm::RSA, 2048), both]).unwrap();
    let certificate = x509_cert::Certificate::from_der(&made.certificate.unwrap()).unwrap();
    let known = certificate.tbs_certificate().subject_public_key_info();
    let known = rsa::PublicKey::from_public_key_der(&known.to_der().unwrap()).unwrap();

    let padded = |padding, hash| {
        let padding = wish(Tag::PADDING, KeyParameterValue::PaddingMode(padding));
        vec![padding, digest(hash)]
    };
    let signing = vec![
        meant_for(&[KeyPurpose::SIGN]),
        padded(PaddingMode::RSA_PKCS1_1_5_SIGN, Digest::SHA_2_512),
    ];
    let signing = begin(&service, "me", signing).unwrap();
    let signature = signing.operation.finish(&Some(MESSAGE.to_vec()), &None);
    let scheme = rsa::Pkcs1v15Sign::new::<sha2::Sha512>();
    let digest = sha2::Sha512::digest(MESSAGE);
    known
        .verify(scheme, &digest, &signature.unwrap().unwrap())
        .unwrap();

    let scheme = rsa::Oaep::<sha2::Sha256, sha1::Sha1>::new_with_mgf_hash();
    let hidden = known.encrypt(&mut rand::rng(), scheme, MESSAGE).unwrap();
    let revealing = vec![
        meant_for(&[KeyPurpose::DECRYPT]),
        padded(PaddingMode::RSA_OAEP, Digest::SHA_2_256),
    ];
    let revealing = begin(&service, "me", revealing).unwrap();
    let clear = revealing.operation.finish(&Some(hidden), &None).unwrap();
    assert_eq!(clear.as_deref(), Some(MESSAGE));
}

#[test]
fn both_sides_agree_on_one_secret() {
    let folder = tempfile::tempdir().unwrap();
    let service = service(folder.path());
    let agreeing = || meant_for(&[KeyPurpose::AGREE_KEY]);
    let made = make(&service, "me", vec![kind(Algorithm::EC, 256), agreeing()]).unwrap();
    let certificate = x509_cert::Certificate::from_der(&made.certificate.unwrap()).unwrap();
    let mine = certificate.tbs_certificate().subject_public_key_info();
    let mine = p256::PublicKey::from_public_key_der(&mine.to_der().unwrap()).unwrap();

    let other = p256::SecretKey::from_slice(&[7; 32]).unwrap();
    let theirs = other.public_key().to_public_key_der().unwrap();
    let agreed = begin(&service, "me", vec![agreeing()]).unwrap();
    let agreed = agreed
        .operation
        .finish(&Some(theirs.as_bytes().to_vec()), &None);
    let expected = p256::ecdh::diffie_hellman(other.to_nonzero_scalar(), mine.as_affine());
    assert_eq!(
        agreed.unwrap().as_deref(),
        Some(expected.raw_secret_bytes().as_slice())
    );
}

#[test]
fn keys_are_only_used_for_what_they_were_made_for() {
    let folder = tempfile::tempdir().unwrap();
    let service = service(folder.path());
    let gcm = || block(BlockMode::GCM, PaddingMode::NONE);
    let made = vec![
        kind(Algorithm::AES, 256),
        meant_for(&[KeyPurpose::ENCRYPT]),
        gcm(),
    ];
    make(&service, "secret", made).unwrap();
    let revealing = begin(
        &service,
        "secret",
        vec![meant_for(&[KeyPurpose::DECRYPT]), gcm()],
    );
    assert_eq!(code(&revealing.err().unwrap()), -3);
}

#[test]
fn keys_outlive_the_store_until_they_are_deleted() {
    let folder = tempfile::tempdir().unwrap();
    let hmac = || {
        let bits = wish(Tag::MAC_LENGTH, KeyParameterValue::Integer(256));
        vec![digest(Digest::SHA_2_256), bits]
    };
    let authenticate = |service: &IKeystoreServiceProxy| {
        let signing = vec![meant_for(&[KeyPurpose::SIGN]), hmac()];
        let signing = begin(service, "mark", signing)?;
        signing.operation.finish(&Some(MESSAGE.to_vec()), &None)
    };
    let first = service(folder.path());
    let made = vec![
        kind(Algorithm::HMAC, 256),
        meant_for(&[KeyPurpose::SIGN]),
        hmac(),
    ];
    make(&first, "mark", made).unwrap();
    let mark = authenticate(&first).unwrap();

    let second = service(folder.path());
    assert_eq!(authenticate(&second).unwrap(), mark);
    let listed = second.list_entries(&Domain::APP, &-1).unwrap();
    let aliases: Vec<_> = listed.into_iter().map(|key| key.alias.unwrap()).collect();
    assert_eq!(aliases, ["mark"]);

    second.delete_key(&named("mark")).unwrap();
    assert_eq!(code(&second.get_key_entry(&named("mark")).unwrap_err()), 7);
    let third = service(folder.path());
    assert_eq!(code(&authenticate(&third).unwrap_err()), 7);
}

#[test]
fn uninstalled_apps_leave_no_keys() {
    let folder = tempfile::tempdir().unwrap();
    let keys = Keystore::new(folder.path());
    let service = IKeystoreServiceProxy(keys.service(Phone));
    let purposes = meant_for(&[KeyPurpose::ENCRYPT]);
    make(
        &service,
        "secret",
        vec![kind(Algorithm::AES, 128), purposes],
    )
    .unwrap();
    attestation::attested(&service, "vouched", b"nonce").unwrap();
    keys.forget(Caller::own().user).unwrap();
    assert_eq!(service.get_number_of_entries(&Domain::APP, &-1).unwrap(), 0);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
}
