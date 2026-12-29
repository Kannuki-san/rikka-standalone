use std::fs::Metadata;

pub(super) fn number(_: &Metadata) -> Option<u64> {
    None
}
