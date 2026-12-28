use rikka_android_package::Manifest;
use sha2::{Digest as _, Sha256};

use crate::packages::{from_hex, hex};

const MICROG: &str = "9bd06727e62796c0130eb6dab39b73157451582cbd138e86c468acc395d14165";
const SHOWN: &str = "fake-signature";

pub(crate) fn is_replacement(certificates: &[String]) -> bool {
    matches!(certificates, [only] if hex(&Sha256::digest(from_hex(only))) == MICROG)
}

pub(crate) fn shown_certificate(manifest: &Manifest, certificates: &[String]) -> Option<Vec<u8>> {
    let data = manifest.application.item.meta_data.as_ref()?;
    let shown = data.text(SHOWN)?;
    is_replacement(certificates).then(|| from_hex(&shown))
}
