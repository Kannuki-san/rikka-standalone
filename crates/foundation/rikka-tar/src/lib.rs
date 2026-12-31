//! Walks the members of tar archives from sources nobody vouches for.
//!
//! The headers of one member, long names and extension records included, may take 16 MiB. A
//! compressed archive can otherwise declare a name of many gigabytes in a few kilobytes.

mod stream;

use std::cell::Cell;
use std::io::{self, Read, Seek};
use std::ops::ControlFlow;
use std::rc::Rc;

pub use tar::EntryType;

pub use stream::TarStream;

const LONGEST_HEADERS: u64 = 16 * 1024 * 1024;

/// One member of an archive, which reads as its contents.
pub type Member<'m, 's> = tar::Entry<'m, TarStream<'s>>;

/// Shows each member and its position to `visit` until that breaks off, skipping the contents it
/// leaves unread by seeking.
///
/// # Errors
///
/// Fails when the archive is damaged or cut off, when a member's headers are too long, and with
/// what `visit` fails with.
pub fn visit_stored<E: From<io::Error>>(
    source: &mut (impl Read + Seek),
    visit: impl FnMut(usize, &mut Member<'_, '_>) -> Result<ControlFlow<()>, E>,
) -> Result<(), E> {
    let readable = Rc::new(Cell::new(0));
    visit_members(
        TarStream::stored(source, Rc::clone(&readable))?,
        &readable,
        visit,
    )
}

/// Shows each member and its position to `visit` until that breaks off, reading through the
/// contents it leaves unread.
///
/// # Errors
///
/// Fails like [`visit_stored`].
pub fn visit_decoded<E: From<io::Error>>(
    decoder: impl Read,
    visit: impl FnMut(usize, &mut Member<'_, '_>) -> Result<ControlFlow<()>, E>,
) -> Result<(), E> {
    let readable = Rc::new(Cell::new(0));
    visit_members(
        TarStream::decoded(decoder, Rc::clone(&readable)),
        &readable,
        visit,
    )
}

fn visit_members<E: From<io::Error>>(
    stream: TarStream<'_>,
    readable: &Cell<u64>,
    mut visit: impl FnMut(usize, &mut Member<'_, '_>) -> Result<ControlFlow<()>, E>,
) -> Result<(), E> {
    let mut archive = tar::Archive::new(stream);
    let mut members = archive.entries_with_seek()?;
    for position in 0.. {
        readable.set(LONGEST_HEADERS);
        let Some(member) = members.next() else {
            break;
        };
        readable.set(u64::MAX);
        if visit(position, &mut member?)?.is_break() {
            break;
        }
    }
    Ok(())
}
