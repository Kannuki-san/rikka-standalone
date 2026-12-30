//! The store apps keep their secret keys in. Keys never leave it: apps only have
//! it use them. It vouches for keys as Android's key attestation does, and says
//! truthfully that software keeps them on a system nobody verified. Limits it
//! does not enforce are left out.

mod attestation;
mod certificate;
mod der;
mod digest;
mod error;
mod material;
mod operation;
mod parameters;
mod service;
mod store;

pub use attestation::{Build, Owner, Platform};
pub use service::Keystore;
