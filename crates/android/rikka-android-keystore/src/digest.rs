use rikka_android_interfaces::android::hardware::security::keymint::Digest;
use sha1::Sha1;
use sha2::{Digest as _, Sha224, Sha256, Sha384, Sha512};

use crate::error::{Refusal, Result};

/// How a message is made short before it is signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hash {
    /// Whoever asks has done that already.
    None,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    pub(crate) fn new(digest: Digest) -> Result<Self> {
        Ok(match digest {
            Digest::NONE => Self::None,
            Digest::SHA1 => Self::Sha1,
            Digest::SHA_2_224 => Self::Sha224,
            Digest::SHA_2_256 => Self::Sha256,
            Digest::SHA_2_384 => Self::Sha384,
            Digest::SHA_2_512 => Self::Sha512,
            _ => return Err(Refusal::UnsupportedDigest.into()),
        })
    }

    pub(crate) fn of(self, message: &[u8]) -> Vec<u8> {
        match self {
            Self::None => message.to_vec(),
            Self::Sha1 => Sha1::digest(message).to_vec(),
            Self::Sha224 => Sha224::digest(message).to_vec(),
            Self::Sha256 => Sha256::digest(message).to_vec(),
            Self::Sha384 => Sha384::digest(message).to_vec(),
            Self::Sha512 => Sha512::digest(message).to_vec(),
        }
    }
}

/// Calls something generic over a hash function with the one that is meant.
macro_rules! with_hash {
    ($hash:expr, $kind:ident => $what:expr) => {
        match $hash {
            crate::digest::Hash::Sha1 => {
                type $kind = sha1::Sha1;
                Ok($what)
            }
            crate::digest::Hash::Sha224 => {
                type $kind = sha2::Sha224;
                Ok($what)
            }
            crate::digest::Hash::Sha256 => {
                type $kind = sha2::Sha256;
                Ok($what)
            }
            crate::digest::Hash::Sha384 => {
                type $kind = sha2::Sha384;
                Ok($what)
            }
            crate::digest::Hash::Sha512 => {
                type $kind = sha2::Sha512;
                Ok($what)
            }
            crate::digest::Hash::None => Err(rikka_android_binder::Error::from(
                crate::error::Refusal::UnsupportedDigest,
            )),
        }
    };
}
pub(crate) use with_hash;
