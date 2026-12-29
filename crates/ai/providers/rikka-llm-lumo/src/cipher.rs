use rikka_proton_api::base64;
use rikka_proton_pgp::{Pgp, PublicKey, SymmetricKey, random_uuid};

use rikka_llm::{Error, Result};

#[derive(Clone, Debug)]
pub(crate) struct Cipher {
    key: SymmetricKey,
    request: String,
}

impl Cipher {
    pub(crate) fn generate() -> Cipher {
        Cipher {
            key: SymmetricKey::generate(),
            request: random_uuid(),
        }
    }

    pub(crate) fn request(&self) -> &str {
        &self.request
    }

    pub(crate) fn wrapped_for(&self, recipient: &PublicKey) -> Result<String> {
        let wrapped = Pgp::new()
            .encrypt()
            .to(recipient.clone())
            .message(self.key.as_bytes())
            .map_err(unencrypted)?;
        Ok(base64::encode(wrapped))
    }

    pub(crate) fn seal(&self, plain: impl AsRef<[u8]>) -> Result<String> {
        let context = format!("lumo.request.{}.turn", self.request);
        let sealed = self.key.seal(plain, context).map_err(unencrypted)?;
        Ok(base64::encode(sealed))
    }

    pub(crate) fn open(&self, sealed: &str) -> Result<String> {
        let unreadable = || Error::Malformed("part of the answer cannot be decrypted".to_owned());
        let sealed = base64::decode(sealed).map_err(|_| unreadable())?;
        let context = format!("lumo.response.{}.chunk", self.request);
        let plain = self.key.open(sealed, context).map_err(|_| unreadable())?;
        String::from_utf8(plain).map_err(|_| unreadable())
    }
}

pub(crate) fn unencrypted(error: rikka_proton_pgp::Error) -> Error {
    Error::Rejected(format!("the request cannot be encrypted: {error}"))
}
