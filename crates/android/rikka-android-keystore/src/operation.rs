use aes::cipher::block_padding::{NoPadding, Pkcs7};
use aes::cipher::{
    BlockModeDecrypt as _, BlockModeEncrypt as _, KeyInit as _, KeyIvInit as _, StreamCipher as _,
};
use aes::{Aes128, Aes192, Aes256};
use aes_gcm::AesGcm;
use aes_gcm::aead::consts::{U12, U16};
use aes_gcm::aead::{Aead as _, Payload};
use hmac::{Hmac, Mac as _};
use p256::ecdsa::signature::hazmat::PrehashSigner as _;
use p256::pkcs8::DecodePublicKey as _;
use rikka_android_interfaces::android::hardware::security::keymint::{
    BlockMode, KeyParameter, KeyParameterValue, KeyPurpose, PaddingMode, Tag,
};
use rsa::{Oaep, Pkcs1v15Encrypt, Pkcs1v15Sign, Pss};

use crate::digest::{Hash, with_hash};
use crate::error::{Refusal, Result};
use crate::material::{Material, random};
use crate::parameters::{Parameters, tag};

const BLOCK_LEN: usize = 16;
const GCM_NONCE_LEN: usize = 12;
const GCM_TAG_LEN: usize = 16;

/// One use of a key, which collects the message until it is whole.
#[derive(Debug)]
pub(crate) struct Operation {
    material: Material,
    deed: Deed,
    message: Vec<u8>,
    associated: Vec<u8>,
}

#[derive(Debug)]
enum Deed {
    Aes {
        mode: BlockMode,
        is_padded: bool,
        nonce: Vec<u8>,
        tag_len: usize,
        encrypts: bool,
    },
    DecryptRsa {
        padding: PaddingMode,
        hash: Hash,
        mask_hash: Hash,
    },
    Sign {
        padding: PaddingMode,
        hash: Hash,
    },
    Authenticate {
        hash: Hash,
        len: usize,
        verifies: bool,
    },
    Agree,
}

impl Operation {
    /// Begins to use a key, and says what the other side needs to know.
    pub(crate) fn begin(
        material: Material,
        made_with: Parameters<'_>,
        parameters: Parameters<'_>,
    ) -> Result<(Self, Vec<KeyParameter>)> {
        let purpose = parameters.purpose().ok_or(Refusal::UnsupportedPurpose)?;
        if !made_with.has_purpose(purpose) {
            return Err(Refusal::IncompatiblePurpose.into());
        }
        let hash = || match parameters.digest().or_else(|| made_with.digest()) {
            Some(digest) => Hash::new(digest),
            None => Ok(Hash::None),
        };
        let padding = parameters.padding().unwrap_or(PaddingMode::NONE);
        let mut told = Vec::new();
        let deed = match (&material, purpose) {
            (Material::Aes(_), KeyPurpose::ENCRYPT | KeyPurpose::DECRYPT) => {
                let encrypts = purpose == KeyPurpose::ENCRYPT;
                let mode = parameters.block_mode();
                let mode = mode.ok_or(Refusal::UnsupportedBlockMode)?;
                let nonce_len = match mode {
                    BlockMode::ECB => 0,
                    BlockMode::GCM => GCM_NONCE_LEN,
                    BlockMode::CBC | BlockMode::CTR => BLOCK_LEN,
                    _ => return Err(Refusal::UnsupportedBlockMode.into()),
                };
                let nonce = match parameters.bytes(tag::NONCE) {
                    Some(nonce) if nonce.len() != nonce_len => {
                        return Err(Refusal::InvalidNonce.into());
                    }
                    Some(nonce) => nonce.to_vec(),
                    None if encrypts => random(nonce_len)?,
                    None if nonce_len == 0 => Vec::new(),
                    None => return Err(Refusal::InvalidNonce.into()),
                };
                if encrypts && nonce_len > 0 {
                    told.push(KeyParameter {
                        tag: Tag(tag::NONCE),
                        value: Some(KeyParameterValue::Blob(Some(nonce.clone()))),
                    });
                }
                let tag_bits = parameters.number(tag::MAC_LENGTH).unwrap_or(128);
                Deed::Aes {
                    mode,
                    is_padded: padding == PaddingMode::PKCS7,
                    nonce,
                    tag_len: (tag_bits as usize / 8).clamp(12, GCM_TAG_LEN),
                    encrypts,
                }
            }
            (Material::Rsa(_), KeyPurpose::DECRYPT) => {
                let mask = parameters.mask_digest().map(Hash::new);
                Deed::DecryptRsa {
                    padding,
                    hash: hash()?,
                    mask_hash: mask.unwrap_or(Ok(Hash::Sha1))?,
                }
            }
            (
                Material::Rsa(_) | Material::P256(_) | Material::P384(_) | Material::P521(_),
                KeyPurpose::SIGN,
            ) => Deed::Sign {
                padding,
                hash: hash()?,
            },
            (Material::Hmac(_), KeyPurpose::SIGN | KeyPurpose::VERIFY) => {
                let bits = parameters.number(tag::MAC_LENGTH).unwrap_or(i64::MAX);
                Deed::Authenticate {
                    hash: hash()?,
                    len: usize::try_from(bits / 8).unwrap_or(usize::MAX),
                    verifies: purpose == KeyPurpose::VERIFY,
                }
            }
            (
                Material::P256(_) | Material::P384(_) | Material::P521(_),
                KeyPurpose::AGREE_KEY,
            ) => Deed::Agree,
            _ => return Err(Refusal::UnsupportedPurpose.into()),
        };
        let operation = Self {
            material,
            deed,
            message: Vec::new(),
            associated: Vec::new(),
        };
        Ok((operation, told))
    }

    pub(crate) fn associate(&mut self, bytes: &[u8]) {
        self.associated.extend(bytes);
    }

    pub(crate) fn update(&mut self, bytes: &[u8]) {
        self.message.extend(bytes);
    }

    /// Does it to all that was given, and checks a signature if there is one.
    pub(crate) fn finish(self, signature: Option<&[u8]>) -> Result<Vec<u8>> {
        let Self {
            material,
            deed,
            message,
            associated,
        } = self;
        match deed {
            Deed::Aes {
                mode,
                is_padded,
                nonce,
                tag_len,
                encrypts,
            } => {
                let Material::Aes(key) = &material else {
                    return Err(Refusal::UnsupportedAlgorithm.into());
                };
                match mode {
                    BlockMode::GCM => gcm(key, &nonce, &message, &associated, tag_len, encrypts),
                    BlockMode::CTR => counter(key, &nonce, message),
                    BlockMode::CBC => chained(key, &nonce, &message, is_padded, encrypts),
                    _ => single(key, &message, is_padded, encrypts),
                }
            }
            Deed::DecryptRsa {
                padding,
                hash,
                mask_hash,
            } => {
                let Material::Rsa(key) = &material else {
                    return Err(Refusal::UnsupportedAlgorithm.into());
                };
                let clear = match padding {
                    PaddingMode::RSA_PKCS1_1_5_ENCRYPT => key.decrypt(Pkcs1v15Encrypt, &message),
                    PaddingMode::RSA_OAEP => with_hash!(hash, D => {
                        with_hash!(mask_hash, M => {
                            key.decrypt(Oaep::<D, M>::new_with_mgf_hash(), &message)
                        })?
                    })?,
                    _ => return Err(Refusal::UnsupportedPadding.into()),
                };
                clear.map_err(|_| Refusal::InvalidArgument.into())
            }
            Deed::Sign { padding, hash } => sign(&material, hash, padding, &message),
            Deed::Authenticate {
                hash,
                len,
                verifies,
            } => {
                let Material::Hmac(key) = &material else {
                    return Err(Refusal::UnsupportedAlgorithm.into());
                };
                let mut code = with_hash!(hash, D => {
                    let mut mac = <Hmac<D> as hmac::KeyInit>::new_from_slice(key)
                        .map_err(|_| Refusal::UnsupportedKeySize)?;
                    mac.update(&message);
                    mac.finalize().into_bytes().to_vec()
                })?;
                if !verifies {
                    code.truncate(len);
                    return Ok(code);
                }
                let given = signature.unwrap_or_default();
                let known = code.get(..given.len()).unwrap_or_default();
                let differs = known
                    .iter()
                    .zip(given)
                    .fold(0, |differs, (one, other)| differs | (one ^ other));
                match differs == 0 && given.len() >= 8 && known.len() == given.len() {
                    true => Ok(Vec::new()),
                    false => Err(Refusal::VerificationFailed.into()),
                }
            }
            Deed::Agree => agree(&material, &message),
        }
    }
}

/// Signs a message with one of a pair of keys.
pub(crate) fn sign(
    material: &Material,
    hash: Hash,
    padding: PaddingMode,
    message: &[u8],
) -> Result<Vec<u8>> {
    let failed = |_| Refusal::Unknown;
    let digest = hash.of(message);
    match material {
        Material::Rsa(key) => {
            let signature = match (padding, hash) {
                (PaddingMode::RSA_PSS, _) => with_hash!(hash, D => {
                    key.sign_with_rng(&mut rand::rng(), Pss::<D>::new(), &digest)
                })?,
                (PaddingMode::RSA_PKCS1_1_5_SIGN, Hash::None) => {
                    key.sign(Pkcs1v15Sign::new_unprefixed(), &digest)
                }
                (PaddingMode::RSA_PKCS1_1_5_SIGN, _) => with_hash!(hash, D => {
                    key.sign(Pkcs1v15Sign::new::<D>(), &digest)
                })?,
                _ => return Err(Refusal::UnsupportedPadding.into()),
            };
            Ok(signature.map_err(|_| Refusal::InvalidInputLength)?)
        }
        Material::P256(key) => {
            let signature: p256::ecdsa::DerSignature = p256::ecdsa::SigningKey::from(key)
                .sign_prehash(&stretched(&digest, 32))
                .map_err(failed)?;
            Ok(signature.as_bytes().to_vec())
        }
        Material::P384(key) => {
            let signature: p384::ecdsa::DerSignature = p384::ecdsa::SigningKey::from(key)
                .sign_prehash(&stretched(&digest, 48))
                .map_err(failed)?;
            Ok(signature.as_bytes().to_vec())
        }
        Material::P521(key) => {
            let signature: p521::ecdsa::DerSignature = p521::ecdsa::SigningKey::from(&**key)
                .sign_prehash(&stretched(&digest, 66))
                .map_err(failed)?;
            Ok(signature.as_bytes().to_vec())
        }
        Material::Aes(_) | Material::Hmac(_) => Err(Refusal::UnsupportedPurpose.into()),
    }
}

/// A digest that is shorter than the numbers of a curve, which stands for the
/// same number with zeros before it.
fn stretched(digest: &[u8], len: usize) -> Vec<u8> {
    let missing = len.saturating_sub(digest.len());
    let zeros = std::iter::repeat_n(0, missing);
    zeros.chain(digest.iter().copied()).collect()
}

/// The secret two sides share, from one's own key and the other's public one.
fn agree(material: &Material, other: &[u8]) -> Result<Vec<u8>> {
    let invalid = |_| Refusal::InvalidArgument;
    Ok(match material {
        Material::P256(key) => {
            let other = p256::PublicKey::from_public_key_der(other).map_err(invalid)?;
            let shared = p256::ecdh::diffie_hellman(key.to_nonzero_scalar(), other.as_affine());
            shared.raw_secret_bytes().to_vec()
        }
        Material::P384(key) => {
            let other = p384::PublicKey::from_public_key_der(other).map_err(invalid)?;
            let shared = p384::ecdh::diffie_hellman(key.to_nonzero_scalar(), other.as_affine());
            shared.raw_secret_bytes().to_vec()
        }
        Material::P521(key) => {
            let other = p521::PublicKey::from_public_key_der(other).map_err(invalid)?;
            let shared = p521::ecdh::diffie_hellman(key.to_nonzero_scalar(), other.as_affine());
            shared.raw_secret_bytes().to_vec()
        }
        _ => return Err(Refusal::UnsupportedPurpose.into()),
    })
}

/// Does something with the AES a key of its length is for.
macro_rules! with_aes {
    ($key:expr, $kind:ident => $what:expr) => {
        match $key.len() {
            16 => {
                type $kind = Aes128;
                $what
            }
            24 => {
                type $kind = Aes192;
                $what
            }
            32 => {
                type $kind = Aes256;
                $what
            }
            _ => Err(Refusal::UnsupportedKeySize.into()),
        }
    };
}

fn gcm(
    key: &[u8],
    nonce: &[u8],
    message: &[u8],
    associated: &[u8],
    tag_len: usize,
    encrypts: bool,
) -> Result<Vec<u8>> {
    if tag_len != GCM_TAG_LEN {
        return Err(Refusal::InvalidArgument.into());
    }
    let nonce = nonce.try_into().map_err(|_| Refusal::InvalidNonce)?;
    let payload = Payload {
        msg: message,
        aad: associated,
    };
    with_aes!(key, A => {
        let cipher = AesGcm::<A, U12, U16>::new_from_slice(key)
            .map_err(|_| Refusal::UnsupportedKeySize)?;
        let done = match encrypts {
            true => cipher.encrypt(nonce, payload),
            false => cipher.decrypt(nonce, payload),
        };
        done.map_err(|_| Refusal::VerificationFailed.into())
    })
}

fn counter(key: &[u8], nonce: &[u8], mut message: Vec<u8>) -> Result<Vec<u8>> {
    with_aes!(key, A => {
        let mut cipher = ctr::Ctr128BE::<A>::new_from_slices(key, nonce)
            .map_err(|_| Refusal::InvalidNonce)?;
        cipher.apply_keystream(&mut message);
        Ok(message)
    })
}

fn chained(
    key: &[u8],
    nonce: &[u8],
    message: &[u8],
    is_padded: bool,
    encrypts: bool,
) -> Result<Vec<u8>> {
    if !(is_padded && encrypts) && !message.len().is_multiple_of(BLOCK_LEN) {
        return Err(Refusal::InvalidInputLength.into());
    }
    let mut buffer = message.to_vec();
    if encrypts {
        buffer.resize(message.len() + BLOCK_LEN, 0);
    }
    with_aes!(key, A => {
        let done = if encrypts {
            let cipher = cbc::Encryptor::<A>::new_from_slices(key, nonce)
                .map_err(|_| Refusal::InvalidNonce)?;
            match is_padded {
                true => cipher.encrypt_padded::<Pkcs7>(&mut buffer, message.len()),
                false => cipher.encrypt_padded::<NoPadding>(&mut buffer, message.len()),
            }
            .map_err(|_| Refusal::InvalidInputLength)?
        } else {
            let cipher = cbc::Decryptor::<A>::new_from_slices(key, nonce)
                .map_err(|_| Refusal::InvalidNonce)?;
            match is_padded {
                true => cipher.decrypt_padded::<Pkcs7>(&mut buffer),
                false => cipher.decrypt_padded::<NoPadding>(&mut buffer),
            }
            .map_err(|_| Refusal::InvalidArgument)?
        };
        Ok(done.to_vec())
    })
}

/// Every block by itself, which is chaining from nothing one block at a time.
fn single(key: &[u8], message: &[u8], is_padded: bool, encrypts: bool) -> Result<Vec<u8>> {
    const NOTHING: [u8; BLOCK_LEN] = [0; BLOCK_LEN];
    let whole = message.chunks_exact(BLOCK_LEN);
    let rest = whole.remainder();
    if !rest.is_empty() && !(is_padded && encrypts) {
        return Err(Refusal::InvalidInputLength.into());
    }
    let mut done = Vec::with_capacity(message.len() + BLOCK_LEN);
    for block in whole {
        done.extend(chained(key, &NOTHING, block, false, encrypts)?);
    }
    if !is_padded {
        return Ok(done);
    }
    if encrypts {
        done.extend(chained(key, &NOTHING, rest, true, true)?);
        return Ok(done);
    }
    let padding = usize::from(done.last().copied().unwrap_or(0));
    let is_valid = (1..=BLOCK_LEN).contains(&padding)
        && done.len() >= padding
        && done[done.len() - padding..]
            .iter()
            .all(|byte| usize::from(*byte) == padding);
    if !is_valid {
        return Err(Refusal::InvalidArgument.into());
    }
    done.truncate(done.len() - padding);
    Ok(done)
}
