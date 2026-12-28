use std::fs;
use std::path::Path;

use rikka_nt_abi::NtStatus;
use rikka_nt_signature::{Digests, Error, Result, Roots, check_carried, check_listed};

use crate::session::Session;
use crate::text::from_utf16_bytes;

const INVALID_IMAGE_HASH: NtStatus = NtStatus(0xc000_0428);
const CATALOGS: &str = "Windows\\System32\\CatRoot\\{F750E6C3-38EE-11D1-85E5-00C04FC295EE}";

fn find_in_catalogs(digests: &Digests<'_>, roots: &Roots) -> Result<String> {
    let volume = &Session::current().volume;
    let folder = volume.resolve(CATALOGS);
    let layers = volume.layers();
    let catalogs = layers
        .entries(&folder)
        .inspect_err(|error| tracing::warn!("failed to list catalogs: {error}"))
        .unwrap_or_default();
    let mut failure = Error::NotSigned;
    for catalog in catalogs {
        let path = folder.join(catalog.name);
        let bytes = match fs::read(layers.actual(&path)) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!("failed to read catalog {}: {error}", path.display());
                continue;
            }
        };
        match check_listed(digests, &bytes, roots) {
            Ok(signer) => return Ok(signer),
            Err(Error::NotSigned) => {}
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

fn signer_of(file: &[u8]) -> Result<String> {
    let roots = Roots::of_microsoft();
    let digests = Digests::of(file)?;
    match check_carried(&digests, &roots) {
        Err(Error::NotSigned) => find_in_catalogs(&digests, &roots),
        checked => checked,
    }
}

pub(crate) fn are_checked() -> bool {
    const CONTROL: &str = "\\Registry\\Machine\\System\\CurrentControlSet\\Control";
    const OPTIONS: &str = "SystemStartOptions";
    const UNCHECKED: &str = "NOINTEGRITYCHECKS";
    let control = Session::current().registry.open(None, CONTROL);
    let options = control.ok().and_then(|control| control.value(OPTIONS));
    let options = options.and_then(|options| from_utf16_bytes(&options.data).ok());
    !options.is_some_and(|options| options.to_ascii_uppercase().contains(UNCHECKED))
}

pub(super) fn check(path: &Path, file: &[u8]) -> std::result::Result<(), NtStatus> {
    if !are_checked() {
        return Ok(());
    }
    match signer_of(file) {
        Ok(signer) => {
            tracing::debug!(signer, "driver is signed");
            Ok(())
        }
        Err(error) => {
            tracing::warn!("driver {} is refused: {error}", path.display());
            Err(INVALID_IMAGE_HASH)
        }
    }
}
