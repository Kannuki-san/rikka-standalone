use std::io::{self, Cursor, Read};
use std::ops::ControlFlow;

use rikka_tar::{EntryType, Member, visit_decoded, visit_stored};

const LONG: u64 = 20 << 20;

fn archive(fill: impl FnOnce(&mut tar::Builder<Vec<u8>>)) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    fill(&mut builder);
    builder.into_inner().unwrap()
}

fn header(kind: EntryType, size: u64) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(kind);
    header.set_mode(0o644);
    header.set_size(size);
    header.set_path("member").unwrap();
    header.set_cksum();
    header
}

fn names(data: &[u8], stored: bool) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    let visit = |position: usize, member: &mut Member<'_, '_>| {
        assert_eq!(position, names.len());
        names.push(member.path()?.display().to_string());
        Ok::<_, io::Error>(ControlFlow::Continue(()))
    };
    match stored {
        true => visit_stored(&mut Cursor::new(data), visit)?,
        false => visit_decoded(data, visit)?,
    }
    Ok(names)
}

#[test]
fn headers_of_one_member_are_bounded() {
    for kind in [
        EntryType::GNULongName,
        EntryType::GNULongLink,
        EntryType::XHeader,
    ] {
        let hostile = archive(|builder| {
            builder
                .append(&header(kind, LONG), io::repeat(b'a').take(LONG))
                .unwrap();
            builder
                .append(&header(EntryType::Regular, 0), io::empty())
                .unwrap();
        });
        for stored in [true, false] {
            assert!(names(&hostile, stored).is_err(), "{kind:?}");
        }
    }
}

#[test]
fn contents_of_any_size_are_skipped_or_read() {
    let long_name = "folder/".repeat(100) + "file";
    let whole = archive(|builder| {
        builder
            .append(
                &header(EntryType::Regular, LONG),
                io::repeat(b'a').take(LONG),
            )
            .unwrap();
        builder
            .append_data(&mut header(EntryType::Regular, 4), &long_name, &b"data"[..])
            .unwrap();
    });
    for stored in [true, false] {
        assert_eq!(names(&whole, stored).unwrap(), ["member", &long_name]);
    }

    let mut read = Vec::new();
    visit_decoded(&whole[..], |_, member| {
        read.push(member.read_to_end(&mut Vec::new())?);
        Ok::<_, io::Error>(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(read, [LONG as usize, 4]);
}

#[test]
fn archive_cut_inside_a_member_is_refused() {
    let whole = archive(|builder| {
        builder
            .append(&header(EntryType::Regular, 4000), &[b'a'; 4000][..])
            .unwrap();
    });
    for stored in [true, false] {
        assert!(names(&whole[..2048], stored).is_err());
    }
}
