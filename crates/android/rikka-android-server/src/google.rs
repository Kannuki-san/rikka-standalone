use std::sync::Arc;

use rikka_android_home::{Edition, GoogleServices};
use rikka_android_package::Manifest;
use rikka_android_types::Uri;
use rikka_types::hex;
use sha2::{Digest as _, Sha256};

use crate::signing::Signing;
use crate::{Result, System};

const RESERVED: [&str; 3] = [
    GoogleServices::FRAMEWORK,
    GoogleServices::SERVICES,
    GoogleServices::STORE,
];
const GOOGLE: [&str; 3] = [
    "f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83",
    "7ce83c1b71f3d572fed04c8d40c5cb10ff75e6d87d9df6fbd53f0468c2905053",
    "5f2391277b1dbd489000467e4c2fa6af802430080457dce2f618992e9dfb5402",
];
const MICROG: &str = "9bd06727e62796c0130eb6dab39b73157451582cbd138e86c468acc395d14165";
const SHOWN: &str = "fake-signature";
const VALUES: &str = "content://com.google.android.gsf.gservices";
const DEVICE: &str = "android_id";
const VALUE: &str = "value";
const UNKNOWN: &str = "0";

fn signer(signing: &Signing) -> Option<Edition> {
    let digest = hex::encode(Sha256::digest(hex::decode(signing.only()?).ok()?));
    match digest.as_str() {
        MICROG => Some(Edition::MicroG),
        digest => GOOGLE.contains(&digest).then_some(Edition::Google),
    }
}

pub(crate) fn edition(package: &str, signing: &Signing) -> Option<Edition> {
    RESERVED
        .contains(&package)
        .then(|| signer(signing))
        .flatten()
}

pub(crate) fn is_forged(package: &str, signing: &Signing) -> bool {
    RESERVED.contains(&package) && signer(signing).is_none()
}

pub(crate) fn is_replacement(signing: &Signing) -> bool {
    signer(signing) == Some(Edition::MicroG)
}

impl System {
    /// The number Google knows this device by, once it has given one.
    pub fn google_device(self: &Arc<Self>) -> Result<Option<String>> {
        let address = Uri(VALUES.to_owned());
        let Some(remote) = self.remote(&address) else {
            return Ok(None);
        };
        let remote = remote.on_behalf_of(GoogleServices::SERVICES);
        let table = remote.query(&address, &[VALUE], &[DEVICE])?;
        let device = table.and_then(|table| table.text(0, VALUE).map(str::to_owned));
        Ok(device.filter(|device| device != UNKNOWN))
    }
}

pub(crate) fn shown_certificate(manifest: &Manifest, signing: &Signing) -> Option<Vec<u8>> {
    let data = manifest.application.item.meta_data.as_ref()?;
    let shown = data.text(SHOWN)?;
    hex::decode(shown).ok().filter(|_| is_replacement(signing))
}
