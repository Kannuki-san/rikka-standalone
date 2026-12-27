use sha2::{Digest, Sha256};

/// The name of a shader: a digest of the code the driver is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShaderKey(pub(crate) [u8; Self::LEN]);

impl ShaderKey {
    pub(crate) const LEN: usize = 16;

    pub fn of(code: &[u8]) -> Self {
        Self(digest(code))
    }
}

pub(crate) fn digest(bytes: &[u8]) -> [u8; ShaderKey::LEN] {
    let digest = Sha256::digest(bytes);
    std::array::from_fn(|index| digest[index])
}
