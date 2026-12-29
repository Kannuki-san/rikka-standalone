//! The place programs of Android run in: users of their own and a file system
//! laid out as on a device, made without any rights of the administrator.

mod error;
mod identities;
mod mounts;
mod namespaces;

pub use error::{Error, Result};
pub use identities::{APP_START, ISOLATED_START, Identities, MEDIA_GROUP, ROOT, SYSTEM};
pub use mounts::{Layout, bind_file};
pub use namespaces::{separate, separate_mounts};
