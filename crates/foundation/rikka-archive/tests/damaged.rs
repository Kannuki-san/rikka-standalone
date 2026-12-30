use std::io::{Cursor, Error, Write};

use rikka_archive::{Archive, ArchiveWriter, CreateOptions, Format};
use rikka_test_property::Property;

const PASSWORD: &str = "hunter2";
const MOST_READ: usize = 1 << 22;

struct Bounded(usize);

impl Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or_else(|| Error::other("enough was read"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn written(format: Format, options: CreateOptions<'_>) -> Vec<u8> {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("original");
    let mut writer = ArchiveWriter::create_as(&path, format, options).unwrap();
    if format.is_container() {
        writer.add_directory("docs").unwrap();
        let long = format!("docs/{}.txt", "long".repeat(40));
        writer.add_bytes(&long, b"hello").unwrap();
    }
    let text = "the quick brown fox ".repeat(200);
    writer.add_bytes("data.txt", text.as_bytes()).unwrap();
    writer.finish().unwrap();
    std::fs::read(&path).unwrap()
}

#[test]
fn damaged_archives_never_panic() {
    let mut originals: Vec<Vec<u8>> = Format::ALL
        .into_iter()
        .map(|format| written(format, CreateOptions::new()))
        .collect();
    originals.extend(
        [Format::Zip, Format::SevenZ]
            .map(|format| written(format, CreateOptions::new().password(PASSWORD))),
    );
    Property::new().cases(1024).check(
        |source| {
            let original = source.below(originals.len());
            source.damage(&originals[original])
        },
        |damaged| {
            let source = Cursor::new(damaged.0);
            let Ok(mut archive) = Archive::from_reader_with_password(source, PASSWORD) else {
                return;
            };
            for index in 0..archive.len() {
                let _ = archive.copy_entry(index, &mut Bounded(MOST_READ));
                let _ = archive.read_link(index);
            }
        },
    );
}
