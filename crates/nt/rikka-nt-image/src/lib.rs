//! Reads Portable Executable images, lays them out as the loader sees them and
//! finds the system call stubs of `ntdll.dll` and `win32u.dll`.

mod api_sets;
mod error;
mod exports;
mod headers;
mod image;
mod imports;
mod language;
mod library;
mod managed;
mod read;
mod relocations;
mod resources;
mod stubs;
mod templates;
mod version;
mod wrapper;
mod writer;

pub use api_sets::ApiSets;
pub use error::{Error, Result};
pub use exports::{Export, Exports};
pub use headers::{Directory, Headers, Machine, Protection, Section, Subsystem};
pub use image::{FlatImage, Image};
pub use imports::ImportedLibrary;
pub use library::{LibraryBuilder, LibraryExport, LibraryFile};
pub use managed::Managed;
pub use relocations::relocate;
pub use resources::Resources;
pub use stubs::{
    STUB_LEN, STUB_RETURN_AT, SystemCall, redirected_stub, redirected_stubs, restored_stubs,
};
pub use wrapper::{WrappedSection, Wrapper, WrapperBuilder};
