use std::fs::Metadata;
use std::os::unix::fs::MetadataExt as _;

pub(super) fn number(metadata: &Metadata) -> Option<u64> {
    Some(metadata.ino())
}
