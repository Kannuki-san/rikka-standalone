use rikka_android_package::Signer;
use rikka_types::hex;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Capability {
    Update = 1,
    Permission = 1 << 2,
    Account = 1 << 4,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Signing {
    certificates: Vec<String>,
    scheme: i32,
    #[serde(default)]
    past: Vec<Past>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Past {
    certificate: String,
    capabilities: u32,
}

fn decoded<'a>(certificates: impl Iterator<Item = &'a String>) -> Vec<Vec<u8>> {
    certificates
        .filter_map(|certificate| hex::decode(certificate).ok())
        .collect()
}

impl Signing {
    pub(crate) fn of(signers: &[Signer]) -> Self {
        let past = signers.iter().flat_map(|signer| &signer.past);
        let certificates = signers.iter().map(|signer| &signer.certificate);
        Self {
            certificates: certificates.map(hex::encode).collect(),
            scheme: signers.first().map_or(0, |signer| signer.scheme),
            past: past
                .map(|past| Past {
                    certificate: hex::encode(&past.certificate),
                    capabilities: past.capabilities,
                })
                .collect(),
        }
    }

    pub(crate) fn scheme(&self) -> i32 {
        self.scheme
    }

    pub(crate) fn only(&self) -> Option<&str> {
        match self.certificates.as_slice() {
            [only] => Some(only),
            _ => None,
        }
    }

    pub(crate) fn certificates(&self) -> Vec<Vec<u8>> {
        decoded(self.certificates.iter())
    }

    pub(crate) fn oldest(&self) -> Vec<Vec<u8>> {
        match self.past.first() {
            Some(first) => decoded(std::iter::once(&first.certificate)),
            None => self.certificates(),
        }
    }

    pub(crate) fn history(&self) -> Option<Vec<Vec<u8>>> {
        let past = self.past.iter().map(|past| &past.certificate);
        (!self.past.is_empty()).then(|| decoded(past.chain(&self.certificates)))
    }

    fn follows(&self, other: &Self, is_enough: impl Fn(u32) -> bool) -> bool {
        other.only().is_some_and(|only| {
            let mut past = self.past.iter();
            past.any(|past| past.certificate == only && is_enough(past.capabilities))
        })
    }

    pub(crate) fn trusts(&self, other: &Self, with: Capability) -> bool {
        self.certificates == other.certificates
            || self.follows(other, |capabilities| capabilities & with as u32 != 0)
    }

    pub(crate) fn is_kin_of(&self, other: &Self, with: Capability) -> bool {
        self.trusts(other, with) || other.follows(self, |_| true)
    }
}
