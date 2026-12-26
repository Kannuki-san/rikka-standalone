use std::collections::BTreeMap;

use rikka_wim::{Blob, File, Wim};

const IMAGES: [(&str, &[u8]); 5] = [
    ("lzx", include_bytes!("data/lzx.wim")),
    (
        "lzx, large chunks",
        include_bytes!("data/lzx-large-chunks.wim"),
    ),
    ("xpress", include_bytes!("data/xpress.wim")),
    (
        "xpress, small chunks",
        include_bytes!("data/xpress-small-chunks.wim"),
    ),
    ("lzms, solid", include_bytes!("data/lzms-solid.esd")),
];

fn open(bytes: &[u8]) -> Wim<&[u8]> {
    Wim::open(bytes).expect("the image opens")
}

fn contents(wim: &Wim<&[u8]>, blob: &Blob) -> Vec<u8> {
    let mut bytes = Vec::new();
    wim.reader()
        .read(blob, |piece| {
            bytes.extend_from_slice(piece);
            Ok(())
        })
        .expect("the contents are what their digest says");
    bytes
}

fn walk<'a>(file: &'a File, path: &str, found: &mut BTreeMap<String, &'a File>) {
    for child in &file.children {
        let path = format!("{path}/{}", child.name);
        walk(child, &path, found);
        found.insert(path, child);
    }
}

#[test]
fn every_compression_gives_files_back() {
    for (name, bytes) in IMAGES {
        let wim = open(bytes);
        assert_eq!(wim.descriptions()[0].name, "Own files", "{name}");
        let image = wim.image(1).expect("the image has files");
        let mut files = BTreeMap::new();
        walk(&image.root, "", &mut files);
        let read = |path: &str| {
            let hash = files[path].contents.expect("the file has contents");
            contents(&wim, wim.blob(&hash).expect("the contents are known"))
        };
        let text = String::from_utf8(read("/Folder/text.txt")).expect("the file is text");
        assert_eq!(text.lines().count(), 1500, "{name}");
        assert!(
            text.starts_with("line 1: the quick brown fox number 1 jumps"),
            "{name}"
        );
        assert_eq!(read("/code.bin").len(), 38407, "{name}");
        assert_eq!(read("/Folder/Deep/wave.bin").len(), 36000, "{name}");
        assert_eq!(read("/noise.bin").len(), 5600, "{name}");
    }
}

#[test]
fn files_keep_names_links_and_kinds() {
    let wim = open(IMAGES[0].1);
    let image = wim.image(1).expect("the image has files");
    let mut files = BTreeMap::new();
    walk(&image.root, "", &mut files);
    let names: Vec<_> = files.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "/Folder",
            "/Folder/Deep",
            "/Folder/Deep/wave.bin",
            "/Folder/linked.txt",
            "/Folder/text.txt",
            "/code.bin",
            "/empty.txt",
            "/link.txt",
            "/noise.bin",
            "/twin.txt",
        ]
    );
    let group = files["/Folder/text.txt"].link_group;
    assert_ne!(group, 0);
    assert_eq!(files["/Folder/linked.txt"].link_group, group);
    assert_ne!(files["/twin.txt"].link_group, group);
    assert_eq!(
        files["/twin.txt"].contents,
        files["/Folder/text.txt"].contents
    );
    assert_eq!(files["/empty.txt"].contents, None);
    assert!(files["/Folder/Deep"].is_directory());
    let link = files["/link.txt"].reparse.expect("the link is one");
    assert_eq!(link.tag, 0xa000_000c);
}

#[test]
fn solid_contents_of_one_chunk_are_read_together() {
    let (_, solid) = IMAGES[4];
    let wim = open(solid);
    let image = wim.image(1).expect("the image has files");
    let mut files = BTreeMap::new();
    walk(&image.root, "", &mut files);
    let blobs = files
        .values()
        .filter_map(|file| wim.blob(&file.contents?).copied());
    let mut hashes = std::collections::HashSet::new();
    let unique: Vec<Blob> = blobs.filter(|blob| hashes.insert(blob.hash)).collect();
    let groups = wim.schedule(unique.clone());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].len(), unique.len());
}
