mod protection;
mod runs;
mod space;
mod watch;

pub use protection::Protect;
pub(crate) use space::{
    Access, AddressSpace, Bounds, Kind, MappedImage, Outcome, Page, Placement, Query, Reservation,
    Source, Stack, View,
};
