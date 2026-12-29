use rikka_android_package::Manifest;
use rikka_types::hex;
use sha2::{Digest as _, Sha256};

const MICROG: &str = "9bd06727e62796c0130eb6dab39b73157451582cbd138e86c468acc395d14165";
const SHOWN: &str = "fake-signature";

pub(crate) fn is_replacement(certificates: &[String]) -> bool {
    let [only] = certificates else {
        return false;
    };
    hex::decode(only).is_ok_and(|only| hex::encode(Sha256::digest(only)) == MICROG)
}

pub(crate) fn shown_certificate(manifest: &Manifest, certificates: &[String]) -> Option<Vec<u8>> {
    let data = manifest.application.item.meta_data.as_ref()?;
    let shown = data.text(SHOWN)?;
    hex::decode(shown)
        .ok()
        .filter(|_| is_replacement(certificates))
}
