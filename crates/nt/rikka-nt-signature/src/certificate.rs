use rsa::{BoxedUint, Pkcs1v15Sign, PublicKey};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

use crate::element::{Element, Elements, tag};
use crate::{Error, Result};

const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01];
const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const KEY_PURPOSES: &[u8] = &[0x55, 0x1d, 0x25];

#[derive(Clone, Copy, Debug)]
pub(crate) enum Algorithm {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Algorithm {
    pub(crate) fn of_digest(name: &[u8]) -> Result<Self> {
        const SHA2: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02];
        const OLD: &[u8] = &[0x2b, 0x0e, 0x03, 0x02, 0x1a];
        match name.strip_prefix(SHA2) {
            Some([1]) => Ok(Self::Sha256),
            Some([2]) => Ok(Self::Sha384),
            Some([3]) => Ok(Self::Sha512),
            None if name == OLD => Ok(Self::Sha1),
            _ => Err(Error::Damaged),
        }
    }

    fn of_signature(name: &[u8]) -> Result<Self> {
        match name.strip_prefix(RSA) {
            Some([5]) => Ok(Self::Sha1),
            Some([11]) => Ok(Self::Sha256),
            Some([12]) => Ok(Self::Sha384),
            Some([13]) => Ok(Self::Sha512),
            _ => Err(Error::WrongSignature),
        }
    }

    pub(crate) fn digest(self, bytes: &[u8]) -> Vec<u8> {
        match self {
            Self::Sha1 => Sha1::digest(bytes).to_vec(),
            Self::Sha256 => Sha256::digest(bytes).to_vec(),
            Self::Sha384 => Sha384::digest(bytes).to_vec(),
            Self::Sha512 => Sha512::digest(bytes).to_vec(),
        }
    }

    fn padding(self) -> Pkcs1v15Sign {
        match self {
            Self::Sha1 => Pkcs1v15Sign::new::<Sha1>(),
            Self::Sha256 => Pkcs1v15Sign::new::<Sha256>(),
            Self::Sha384 => Pkcs1v15Sign::new::<Sha384>(),
            Self::Sha512 => Pkcs1v15Sign::new::<Sha512>(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Certificate<'a> {
    signed: &'a [u8],
    algorithm: &'a [u8],
    signature: &'a [u8],
    pub(crate) serial: &'a [u8],
    pub(crate) issuer: &'a [u8],
    pub(crate) subject: &'a [u8],
    pub(crate) key: &'a [u8],
    extensions: &'a [u8],
}

fn bits(element: Element<'_>) -> Result<&[u8]> {
    match element.body.split_first() {
        Some((0, bits)) => Ok(bits),
        _ => Err(Error::Damaged),
    }
}

impl<'a> Certificate<'a> {
    pub(crate) fn of(element: Element<'a>) -> Result<Self> {
        let mut parts = element.inside();
        let signed = parts.expect(tag::SEQUENCE)?;
        let (algorithm, _) = parts.expect(tag::SEQUENCE)?.named()?;
        let signature = bits(parts.expect(tag::BITS)?)?;
        let mut fields = signed.inside();
        fields.take_if(tag::FIRST);
        let serial = fields.expect(tag::INTEGER)?.body;
        fields.expect(tag::SEQUENCE)?;
        let issuer = fields.expect(tag::SEQUENCE)?.whole;
        fields.expect(tag::SEQUENCE)?;
        let subject = fields.expect(tag::SEQUENCE)?.whole;
        let key = fields.expect(tag::SEQUENCE)?.whole;
        let extensions = fields
            .find(|field| field.tag == tag::FOURTH)
            .map_or(&[][..], |field| field.body);
        Ok(Self {
            signed: signed.whole,
            algorithm,
            signature,
            serial,
            issuer,
            subject,
            key,
            extensions,
        })
    }

    pub(crate) fn parse(bytes: &'a [u8]) -> Result<Self> {
        Self::of(Elements::of(bytes).expect(tag::SEQUENCE)?)
    }

    pub(crate) fn has_signed(&self, digest: &[u8], how: Algorithm, signature: &[u8]) -> Result<()> {
        let mut key = Elements::of(self.key).expect(tag::SEQUENCE)?.inside();
        key.expect(tag::SEQUENCE)?;
        let numbers = bits(key.expect(tag::BITS)?)?;
        let mut numbers = Elements::of(numbers).expect(tag::SEQUENCE)?.inside();
        let mut number = || -> Result<BoxedUint> {
            let number = numbers.expect(tag::INTEGER)?.body;
            let number = number.strip_prefix(&[0]).unwrap_or(number);
            Ok(BoxedUint::from_be_slice_vartime(number))
        };
        let key = PublicKey::new(number()?, number()?).map_err(|_| Error::Damaged)?;
        key.verify(how.padding(), digest, signature)
            .map_err(|_| Error::WrongSignature)
    }

    pub(crate) fn is_issued_by(&self, issuer: &Certificate<'_>) -> Result<()> {
        let how = Algorithm::of_signature(self.algorithm)?;
        issuer.has_signed(&how.digest(self.signed), how, self.signature)
    }

    pub(crate) fn purposes(&self) -> impl Iterator<Item = &'a [u8]> {
        let lists = Elements::of(self.extensions).flat_map(Element::inside);
        let wanted = lists.filter_map(|extension| {
            let (name, mut rest) = extension.named().ok()?;
            let value = rest.find(|part| part.tag == tag::OCTETS)?;
            (name == KEY_PURPOSES).then_some(value.body)
        });
        wanted
            .flat_map(|value| Elements::of(value).flat_map(Element::inside))
            .map(|purpose| purpose.body)
    }

    pub(crate) fn name(&self) -> String {
        let parts = Elements::of(self.subject).flat_map(Element::inside);
        let names = parts.flat_map(Element::inside).filter_map(|part| {
            let (kind, mut rest) = part.named().ok()?;
            let text = rest.next()?.body;
            (kind == COMMON_NAME).then(|| String::from_utf8_lossy(text).into_owned())
        });
        names.last().unwrap_or_default()
    }
}
