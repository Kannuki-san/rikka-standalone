//! Content providers of Android: what offers files and tables to apps under
//! addresses, and how it is reached.

mod cursor;
mod provider;
mod remote;
mod table;
mod window;

pub use provider::{Asking, Provider, Refusal, serve};
pub use remote::Remote;
pub use table::{Cell, Table};

pub(crate) const INTERFACE: &str = "android.content.IContentProvider";

/// The calls of a content provider, by the numbers of Android.
pub(crate) mod call {
    pub(crate) const QUERY: u32 = 1;
    pub(crate) const GET_TYPE: u32 = 2;
    pub(crate) const INSERT: u32 = 3;
    pub(crate) const DELETE: u32 = 4;
    pub(crate) const UPDATE: u32 = 10;
    pub(crate) const BULK_INSERT: u32 = 13;
    pub(crate) const OPEN_FILE: u32 = 14;
    pub(crate) const OPEN_ASSET_FILE: u32 = 15;
    pub(crate) const APPLY_BATCH: u32 = 20;
    pub(crate) const CALL: u32 = 21;
    pub(crate) const GET_STREAM_TYPES: u32 = 22;
    pub(crate) const OPEN_TYPED_ASSET_FILE: u32 = 23;
    pub(crate) const CREATE_CANCELATION_SIGNAL: u32 = 24;
    pub(crate) const CANONICALIZE: u32 = 25;
    pub(crate) const UNCANONICALIZE: u32 = 26;
    pub(crate) const REFRESH: u32 = 27;
    pub(crate) const CHECK_URI_PERMISSION: u32 = 28;
    pub(crate) const GET_TYPE_ASYNC: u32 = 29;
    pub(crate) const GET_TYPE_ANONYMOUS_ASYNC: u32 = 32;
}
