use rikka_android_interfaces::android::hardware::security::keymint::{
    Algorithm, BlockMode, Digest, EcCurve, KeyParameter, KeyParameterValue, KeyPurpose,
    PaddingMode, Tag,
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Parameters<'a>(pub(crate) &'a [KeyParameter]);

pub(crate) fn parameter((tag, value): (Tag, KeyParameterValue)) -> KeyParameter {
    KeyParameter {
        tag,
        value: Some(value),
    }
}

macro_rules! first {
    ($($name:ident: $variant:ident -> $kind:ty,)*) => {
        $(pub(crate) fn $name(self) -> Option<$kind> {
            self.values().find_map(|value| match value {
                KeyParameterValue::$variant(value) => Some(value.clone()),
                _ => None,
            })
        })*
    };
}

pub(crate) mod tag {
    use rikka_android_interfaces::android::hardware::security::keymint::Tag;

    pub(crate) const KEY_SIZE: i32 = Tag::KEY_SIZE.0;
    pub(crate) const RSA_PUBLIC_EXPONENT: i32 = Tag::RSA_PUBLIC_EXPONENT.0;
    pub(crate) const NONCE: i32 = Tag::NONCE.0;
    pub(crate) const MAC_LENGTH: i32 = Tag::MAC_LENGTH.0;
    pub(crate) const OAEP_MGF_DIGEST: i32 = Tag::RSA_OAEP_MGF_DIGEST.0;
    pub(crate) const CERTIFICATE_SERIAL: i32 = Tag::CERTIFICATE_SERIAL.0;
    pub(crate) const CERTIFICATE_SUBJECT: i32 = Tag::CERTIFICATE_SUBJECT.0;
    pub(crate) const CERTIFICATE_NOT_BEFORE: i32 = Tag::CERTIFICATE_NOT_BEFORE.0;
    pub(crate) const CERTIFICATE_NOT_AFTER: i32 = Tag::CERTIFICATE_NOT_AFTER.0;
    pub(crate) const APPLICATION_ID: i32 = Tag::APPLICATION_ID.0;
    pub(crate) const APPLICATION_DATA: i32 = Tag::APPLICATION_DATA.0;
    pub(crate) const ATTESTATION_CHALLENGE: i32 = Tag::ATTESTATION_CHALLENGE.0;
    pub(crate) const INCLUDE_UNIQUE_ID: i32 = Tag::INCLUDE_UNIQUE_ID.0;
    pub(crate) const EC_CURVE: i32 = Tag::EC_CURVE.0;
    pub(crate) const DEVICE_IDS: [i32; 9] = [
        Tag::ATTESTATION_ID_BRAND.0,
        Tag::ATTESTATION_ID_DEVICE.0,
        Tag::ATTESTATION_ID_PRODUCT.0,
        Tag::ATTESTATION_ID_SERIAL.0,
        Tag::ATTESTATION_ID_IMEI.0,
        Tag::ATTESTATION_ID_MEID.0,
        Tag::ATTESTATION_ID_MANUFACTURER.0,
        Tag::ATTESTATION_ID_MODEL.0,
        Tag::ATTESTATION_ID_SECOND_IMEI.0,
    ];
    pub(crate) const PASSING: [i32; 8] = [
        NONCE,
        CERTIFICATE_SERIAL,
        CERTIFICATE_SUBJECT,
        CERTIFICATE_NOT_BEFORE,
        CERTIFICATE_NOT_AFTER,
        APPLICATION_ID,
        APPLICATION_DATA,
        ATTESTATION_CHALLENGE,
    ];
}

impl<'a> Parameters<'a> {
    fn values(self) -> impl Iterator<Item = &'a KeyParameterValue> {
        self.0
            .iter()
            .filter_map(|parameter| parameter.value.as_ref())
    }

    first! {
        algorithm: Algorithm -> Algorithm,
        block_mode: BlockMode -> BlockMode,
        padding: PaddingMode -> PaddingMode,
        curve: EcCurve -> EcCurve,
        purpose: KeyPurpose -> KeyPurpose,
    }

    fn tagged(self, tag: i32) -> impl Iterator<Item = &'a KeyParameterValue> {
        let tagged = self
            .0
            .iter()
            .filter(move |parameter| parameter.tag.0 == tag);
        tagged.filter_map(|parameter| parameter.value.as_ref())
    }

    pub(crate) fn number(self, tag: i32) -> Option<i64> {
        self.tagged(tag).find_map(|value| match value {
            KeyParameterValue::Integer(number) => Some(i64::from(*number)),
            KeyParameterValue::LongInteger(number) | KeyParameterValue::DateTime(number) => {
                Some(*number)
            }
            _ => None,
        })
    }

    pub(crate) fn bytes(self, tag: i32) -> Option<&'a [u8]> {
        self.tagged(tag).find_map(|value| match value {
            KeyParameterValue::Blob(bytes) => bytes.as_deref(),
            _ => None,
        })
    }

    pub(crate) fn has(self, tag: i32) -> bool {
        self.0.iter().any(|parameter| parameter.tag.0 == tag)
    }

    pub(crate) fn has_purpose(self, purpose: KeyPurpose) -> bool {
        self.values()
            .any(|value| matches!(value, KeyParameterValue::KeyPurpose(known) if *known == purpose))
    }

    pub(crate) fn digest(self) -> Option<Digest> {
        self.0
            .iter()
            .filter(|parameter| parameter.tag.0 != tag::OAEP_MGF_DIGEST)
            .find_map(|parameter| match &parameter.value {
                Some(KeyParameterValue::Digest(digest)) => Some(*digest),
                _ => None,
            })
    }

    pub(crate) fn mask_digest(self) -> Option<Digest> {
        self.tagged(tag::OAEP_MGF_DIGEST)
            .find_map(|value| match value {
                KeyParameterValue::Digest(digest) => Some(*digest),
                _ => None,
            })
    }
}
