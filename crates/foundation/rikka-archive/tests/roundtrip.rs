use std::fs;

use rikka_archive::{Archive, ArchiveWriter, CreateOptions, Flow, Format};

fn containers() -> impl Iterator<Item = Format> {
    Format::ALL
        .into_iter()
        .filter(|format| format.is_container())
}

fn single_file_formats() -> impl Iterator<Item = Format> {
    Format::ALL
        .into_iter()
        .filter(|format| !format.is_container())
}

fn payload() -> Vec<u8> {
    (0..400_000u32).map(|index| (index % 251) as u8).collect()
}

#[test]
fn containers_round_trip() {
    for format in containers() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory
            .path()
            .join(format!("test.{}", format.extension()));
        let data = payload();

        let mut writer = ArchiveWriter::create_as(&path, format, CreateOptions::new()).unwrap();
        writer.add_directory("docs").unwrap();
        writer.add_bytes("docs/readme.txt", b"hello").unwrap();
        writer.add_bytes("data.bin", &data).unwrap();
        writer.finish().unwrap();

        assert_eq!(
            rikka_archive::detect(&path).unwrap(),
            format,
            "{format} was not detected from its contents"
        );

        let mut archive = Archive::open(&path).unwrap();
        assert_eq!(archive.format(), format);
        assert_eq!(archive.len(), 3, "{format} entry count");
        assert_eq!(
            archive.read_entry_by_name("docs/readme.txt").unwrap(),
            b"hello",
            "{format} preview"
        );
        assert_eq!(archive.read_entry_by_name("data.bin").unwrap(), data);

        let out = directory.path().join("out");
        let summary = archive.extract(&out).unwrap();
        assert_eq!(summary.files, 2, "{format} extracted files");
        assert_eq!(summary.directories, 1, "{format} extracted directories");
        assert_eq!(
            fs::read(out.join("docs").join("readme.txt")).unwrap(),
            b"hello"
        );
        assert_eq!(fs::read(out.join("data.bin")).unwrap(), data);
    }
}

#[test]
fn single_file_formats_round_trip() {
    for format in single_file_formats() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory
            .path()
            .join(format!("notes.txt.{}", format.extension()));
        let data = payload();

        let mut writer = ArchiveWriter::create_as(&path, format, CreateOptions::new()).unwrap();
        writer.add_bytes("notes.txt", &data).unwrap();
        writer.finish().unwrap();

        assert_eq!(rikka_archive::detect(&path).unwrap(), format);

        let mut archive = Archive::open(&path).unwrap();
        assert_eq!(archive.len(), 1);
        assert_eq!(
            archive.entries()[0].name(),
            "notes.txt",
            "{format} entry name"
        );
        assert_eq!(archive.read_entry(0).unwrap(), data);

        let out = directory.path().join("out");
        archive.extract(&out).unwrap();
        assert_eq!(fs::read(out.join("notes.txt")).unwrap(), data);
    }
}

#[test]
fn directory_trees_round_trip() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("project");
    fs::create_dir_all(source.join("src")).unwrap();
    fs::write(source.join("src").join("main.rs"), "fn main() {}").unwrap();
    fs::write(source.join("README.md"), "# project").unwrap();

    let path = directory.path().join("project.7z");
    rikka_archive::compress(&path, [&source]).unwrap();

    let entries = rikka_archive::list(&path).unwrap();
    let names: Vec<&str> = entries.iter().map(rikka_archive::Entry::name).collect();
    assert!(names.contains(&"project/README.md"), "{names:?}");
    assert!(names.contains(&"project/src/main.rs"), "{names:?}");

    let out = directory.path().join("out");
    rikka_archive::extract(&path, &out).unwrap();
    assert_eq!(
        fs::read_to_string(out.join("project").join("src").join("main.rs")).unwrap(),
        "fn main() {}"
    );
}

#[test]
fn files_changing_while_they_are_packed_never_break_the_archive() {
    for format in containers() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("project");
        fs::create_dir(&source).unwrap();
        let changing = source.join("a.log");
        let pack = |change: &dyn Fn()| {
            fs::write(&changing, "as opened").unwrap();
            fs::write(source.join("b.txt"), "after").unwrap();
            let path = directory.path().join("packed");
            let options = CreateOptions::new().on_progress(|progress| {
                if progress.entry_name.ends_with("a.log") && progress.entry_bytes == 0 {
                    change();
                }
                Flow::Continue
            });
            let mut writer = ArchiveWriter::create_as(&path, format, options)?;
            writer.add_path(&source)?;
            writer.finish()?;
            Archive::open(&path)
        };

        let mut grown = pack(&|| {
            let mut log = fs::File::options().append(true).open(&changing).unwrap();
            std::io::Write::write_all(&mut log, &payload()).unwrap();
        })
        .unwrap();
        for (name, content) in [
            ("project/a.log", &b"as opened"[..]),
            ("project/b.txt", b"after"),
        ] {
            assert_eq!(grown.read_entry_by_name(name).unwrap(), content, "{format}");
        }
        drop(grown);

        let cut = pack(&|| fs::write(&changing, "").unwrap());
        assert!(cut.is_err(), "{format} packed a file that was cut off");
    }
}

#[test]
fn sockets_and_pipes_are_left_out() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("project");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("kept.txt"), "kept").unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(source.join("agent")).unwrap();

    let path = directory.path().join("project.zip");
    rikka_archive::compress(&path, [&source]).unwrap();
    let entries = rikka_archive::list(&path).unwrap();
    let names: Vec<&str> = entries.iter().map(rikka_archive::Entry::name).collect();
    assert_eq!(names, ["project/", "project/kept.txt"]);
}

#[test]
fn symlinks_round_trip() {
    for format in [Format::Zip, Format::SevenZ, Format::Tar, Format::TarGzip] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory
            .path()
            .join(format!("links.{}", format.extension()));

        let mut writer = ArchiveWriter::create_as(&path, format, CreateOptions::new()).unwrap();
        writer.add_bytes("dir/target.txt", b"contents").unwrap();
        writer.add_symlink("dir/link.txt", "target.txt").unwrap();
        writer.finish().unwrap();

        let mut archive = Archive::open(&path).unwrap();
        let index = archive.find("dir/link.txt").unwrap();
        assert!(
            archive.entries()[index].is_symlink(),
            "{format} lost the link marker"
        );
        assert_eq!(archive.read_link(index).unwrap(), "target.txt", "{format}");
    }
}
