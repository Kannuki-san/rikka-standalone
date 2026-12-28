use crate::Result;
use crate::certificate::Certificate;

mod purpose {
    pub(super) const CODE: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x03];
    pub(super) const HARDWARE: &[u8] =
        &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0a, 0x03, 0x05];
    pub(super) const WINDOWS: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0a, 0x03, 0x06];
}

#[derive(Clone, Debug)]
pub(crate) struct Root {
    bytes: Vec<u8>,
    purposes: &'static [&'static [u8]],
}

impl Root {
    pub(crate) fn allows(&self, signer: &Certificate<'_>) -> bool {
        signer
            .purposes()
            .any(|purpose| self.purposes.contains(&purpose))
    }
}

/// The certificates every good signature leads to.
#[derive(Clone, Debug)]
pub struct Roots(Vec<Root>);

impl Roots {
    /// The roots of Microsoft: those that sign Windows and what passed the
    /// tests for hardware, and the one that vouched for other authorities
    /// before that.
    #[must_use]
    pub fn of_microsoft() -> Self {
        const PRODUCTS: &[&[u8]] = &[purpose::HARDWARE, purpose::WINDOWS];
        const OTHERS: &[&[u8]] = &[purpose::CODE];
        let of = |bytes: &[u8], purposes| Root {
            bytes: bytes.to_vec(),
            purposes,
        };
        Self(vec![
            of(include_bytes!("../roots/root-2010.der"), PRODUCTS),
            of(include_bytes!("../roots/root-2011.der"), PRODUCTS),
            of(include_bytes!("../roots/root-2001.der"), PRODUCTS),
            of(
                include_bytes!("../roots/code-verification-root.der"),
                OTHERS,
            ),
        ])
    }

    /// One root of one's own, which vouches for whoever signs hardware.
    #[must_use]
    pub fn single(certificate: Vec<u8>) -> Self {
        Self(vec![Root {
            bytes: certificate,
            purposes: &[purpose::HARDWARE],
        }])
    }

    pub(crate) fn issuer_of(&self, certificate: &Certificate<'_>) -> Result<Option<&Root>> {
        for root in &self.0 {
            let own = Certificate::parse(&root.bytes)?;
            if own.subject == certificate.issuer && certificate.is_issued_by(&own).is_ok() {
                return Ok(Some(root));
            }
        }
        Ok(None)
    }
}
