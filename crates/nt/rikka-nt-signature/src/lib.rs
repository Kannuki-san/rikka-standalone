//! Tells who signed a driver of Windows and that nobody changed it since.
//!
//! A driver carries its signature itself or is listed in a catalog, a signed
//! list of the digests of files. Either way the certificates have to lead to a
//! root of Microsoft and the signer has to be one that may sign drivers.

mod certificate;
mod digests;
mod element;
mod error;
mod message;
mod roots;

pub use digests::Digests;
pub use error::{Error, Result};
pub use roots::Roots;

use message::{Message, kind};

/// Checks the signatures a driver carries and returns who signed it.
///
/// # Errors
///
/// Fails when the driver carries no signature, or none that is good for
/// drivers and for this file.
pub fn check_carried(digests: &Digests<'_>, roots: &Roots) -> Result<String> {
    let mut failure = Error::NotSigned;
    let mut waiting = digests.signatures();
    while let Some(bytes) = waiting.pop() {
        match Message::parse(bytes) {
            Ok(message) => {
                match message
                    .confirm(kind::OF_FILE, |content| digests.are_told_by(content))
                    .and_then(|()| message.signer(roots))
                {
                    Ok(signer) => return Ok(signer),
                    Err(error) => failure = error,
                }
                waiting.extend(message.nested());
            }
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

/// Checks a driver against a catalog and returns who signed the catalog.
///
/// # Errors
///
/// Fails when the catalog does not list the driver or its own signature is not
/// good for drivers.
pub fn check_listed(digests: &Digests<'_>, catalog: &[u8], roots: &Roots) -> Result<String> {
    if !digests.are_in(catalog) {
        return Err(Error::NotSigned);
    }
    let message = Message::parse(catalog)?;
    message.confirm(kind::CATALOG, |content| {
        if digests.are_listed_in(content) {
            Ok(())
        } else {
            Err(Error::NotSigned)
        }
    })?;
    message.signer(roots)
}
