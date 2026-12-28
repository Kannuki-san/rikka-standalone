use p256::elliptic_curve::Generate as _;
use rand::TryRng as _;
use rikka_android_interfaces::android::hardware::security::keymint::{Algorithm, EcCurve};
use rsa::pkcs8::{DecodePrivateKey as _, EncodePrivateKey as _, EncodePublicKey as _};
use rsa::{BoxedUint, PrivateKey, PublicKey};

use crate::error::{Refusal, Result};
use crate::parameters::{Parameters, tag};

const USUAL_EXPONENT: u64 = 65537;

/// A secret, and what it is for.
#[derive(Clone)]
pub(crate) enum Material {
    Aes(Vec<u8>),
    Hmac(Vec<u8>),
    Rsa(Box<PrivateKey>),
    P256(p256::SecretKey),
    P384(p384::SecretKey),
    P521(Box<p521::SecretKey>),
}

impl std::fmt::Debug for Material {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Material")
    }
}

/// Random bytes, or an error if the system has none.
pub(crate) fn random(len: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![0; len];
    rand::rngs::SysRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| Refusal::Unknown)?;
    Ok(bytes)
}

/// The curve a key is for, by its name or by its size.
fn curve(parameters: Parameters<'_>) -> Result<EcCurve> {
    if let Some(curve) = parameters.curve() {
        return Ok(curve);
    }
    match parameters.number(tag::KEY_SIZE) {
        Some(256) => Ok(EcCurve::P_256),
        Some(384) => Ok(EcCurve::P_384),
        Some(521) => Ok(EcCurve::P_521),
        _ => Err(Refusal::UnsupportedCurve.into()),
    }
}

impl Material {
    pub(crate) fn generate(parameters: Parameters<'_>) -> Result<Self> {
        let size = parameters.number(tag::KEY_SIZE);
        match parameters.algorithm() {
            Some(Algorithm::AES) => match size {
                Some(size @ (128 | 192 | 256)) => Ok(Self::Aes(random(size as usize / 8)?)),
                _ => Err(Refusal::UnsupportedKeySize.into()),
            },
            Some(Algorithm::HMAC) => match size {
                Some(size @ 64..=2048) if size % 8 == 0 => {
                    Ok(Self::Hmac(random(size as usize / 8)?))
                }
                _ => Err(Refusal::UnsupportedKeySize.into()),
            },
            Some(Algorithm::RSA) => {
                let size = match size {
                    Some(size @ (2048 | 3072 | 4096)) => size as usize,
                    _ => return Err(Refusal::UnsupportedKeySize.into()),
                };
                let exponent = parameters.number(tag::RSA_PUBLIC_EXPONENT);
                let exponent = exponent.map_or(USUAL_EXPONENT, |exponent| exponent as u64);
                let key = PrivateKey::new_with_exp(
                    &mut rand::rng(),
                    size,
                    BoxedUint::from(exponent),
                );
                Ok(Self::Rsa(Box::new(
                    key.map_err(|_| Refusal::InvalidArgument)?,
                )))
            }
            Some(Algorithm::EC) => Ok(match curve(parameters)? {
                EcCurve::P_256 => Self::P256(p256::SecretKey::generate()),
                EcCurve::P_384 => Self::P384(p384::SecretKey::generate()),
                EcCurve::P_521 => Self::P521(Box::new(p521::SecretKey::generate())),
                _ => return Err(Refusal::UnsupportedCurve.into()),
            }),
            _ => Err(Refusal::UnsupportedAlgorithm.into()),
        }
    }

    /// Takes a key an app already has: its bytes, or PKCS #8 for one of a pair.
    pub(crate) fn import(parameters: Parameters<'_>, bytes: &[u8]) -> Result<Self> {
        let invalid = |_| Refusal::InvalidArgument;
        match parameters.algorithm() {
            Some(Algorithm::AES) if [16, 24, 32].contains(&bytes.len()) => {
                Ok(Self::Aes(bytes.to_vec()))
            }
            Some(Algorithm::HMAC) if !bytes.is_empty() => Ok(Self::Hmac(bytes.to_vec())),
            Some(Algorithm::AES | Algorithm::HMAC) => Err(Refusal::UnsupportedKeySize.into()),
            Some(Algorithm::RSA) => {
                let key = PrivateKey::from_pkcs8_der(bytes).map_err(invalid)?;
                Ok(Self::Rsa(Box::new(key)))
            }
            Some(Algorithm::EC) => {
                if let Ok(key) = p256::SecretKey::from_pkcs8_der(bytes) {
                    return Ok(Self::P256(key));
                }
                if let Ok(key) = p384::SecretKey::from_pkcs8_der(bytes) {
                    return Ok(Self::P384(key));
                }
                let key = p521::SecretKey::from_pkcs8_der(bytes).map_err(invalid)?;
                Ok(Self::P521(Box::new(key)))
            }
            _ => Err(Refusal::UnsupportedAlgorithm.into()),
        }
    }

    /// The key as [`Self::import`] takes it.
    pub(crate) fn export(&self) -> Result<Vec<u8>> {
        let invalid = |_| Refusal::Unknown;
        Ok(match self {
            Self::Aes(bytes) | Self::Hmac(bytes) => bytes.clone(),
            Self::Rsa(key) => key.to_pkcs8_der().map_err(invalid)?.as_bytes().to_vec(),
            Self::P256(key) => key.to_pkcs8_der().map_err(invalid)?.as_bytes().to_vec(),
            Self::P384(key) => key.to_pkcs8_der().map_err(invalid)?.as_bytes().to_vec(),
            Self::P521(key) => key.to_pkcs8_der().map_err(invalid)?.as_bytes().to_vec(),
        })
    }

    /// How many bits the key has.
    pub(crate) fn size(&self) -> i32 {
        use rsa::traits::PublicKeyParts as _;
        match self {
            Self::Aes(bytes) | Self::Hmac(bytes) => bytes.len() as i32 * 8,
            Self::Rsa(key) => key.size() as i32 * 8,
            Self::P256(_) => 256,
            Self::P384(_) => 384,
            Self::P521(_) => 521,
        }
    }

    /// The part of a pair that everybody may know, as certificates have it.
    pub(crate) fn public(&self) -> Result<Option<Vec<u8>>> {
        let invalid = |_| Refusal::Unknown;
        let document = match self {
            Self::Aes(_) | Self::Hmac(_) => return Ok(None),
            Self::Rsa(key) => PublicKey::from(&**key).to_public_key_der(),
            Self::P256(key) => key.public_key().to_public_key_der(),
            Self::P384(key) => key.public_key().to_public_key_der(),
            Self::P521(key) => key.public_key().to_public_key_der(),
        };
        Ok(Some(document.map_err(invalid)?.as_bytes().to_vec()))
    }
}
