use rikka_nt_image::{Headers, Image, Resources};

use crate::support::{OPTIONAL, library, put};

const MENU: u16 = 4;
const DIALOG: u16 = 5;
const TABLE: u16 = 6;
const VERSION: u16 = 16;

const NEUTRAL: u16 = 0;
const ENGLISH: u16 = 0x0409;
const JAPANESE: u16 = 0x0411;
const KOREAN: u16 = 0x0412;
const RUSSIAN: u16 = 0x0419;
const UKRAINIAN: u16 = 0x0422;
const TRADITIONAL_CHINESE: u16 = 0x0404;
const SIMPLIFIED_CHINESE: u16 = 0x0804;

struct Resource {
    kind: u16,
    languages: Vec<(u16, Vec<u8>)>,
}

fn only(kind: u16, language: u16, contents: Vec<u8>) -> Resource {
    Resource {
        kind,
        languages: vec![(language, contents)],
    }
}

enum Node {
    Directory(Vec<(u16, Node)>),
    Contents(Vec<u8>),
}

fn lay_out(node: Node, start: usize, bytes: &mut Vec<u8>) -> u32 {
    const IS_DIRECTORY: u32 = 1 << 31;
    match node {
        Node::Contents(contents) => {
            let address = (start + bytes.len()) as u32;
            let len = contents.len() as u32;
            bytes.extend(contents);
            bytes.resize(bytes.len().next_multiple_of(4), 0);
            let at = bytes.len() as u32;
            bytes.extend([address, len, 0, 0].into_iter().flat_map(u32::to_le_bytes));
            at
        }
        Node::Directory(entries) => {
            let at = bytes.len();
            bytes.resize(at + 16 + entries.len() * 8, 0);
            put(bytes, at + 14, &(entries.len() as u16).to_le_bytes());
            for (index, (number, node)) in entries.into_iter().enumerate() {
                let entry = at + 16 + index * 8;
                let target = lay_out(node, start, bytes);
                put(bytes, entry, &u32::from(number).to_le_bytes());
                put(bytes, entry + 4, &target.to_le_bytes());
            }
            at as u32 | IS_DIRECTORY
        }
    }
}

fn language_of(resources: Vec<Resource>) -> Option<u16> {
    let mut kinds: Vec<(u16, Vec<(u16, Node)>)> = Vec::new();
    for (name, resource) in (1..).zip(resources) {
        let languages = resource.languages.into_iter();
        let languages = languages.map(|(language, contents)| (language, Node::Contents(contents)));
        let entry = (name, Node::Directory(languages.collect()));
        match kinds.iter_mut().find(|(kind, _)| *kind == resource.kind) {
            Some((_, names)) => names.push(entry),
            None => kinds.push((resource.kind, vec![entry])),
        }
    }
    let kinds = kinds.into_iter();
    let root = Node::Directory(
        kinds
            .map(|(kind, names)| (kind, Node::Directory(names)))
            .collect(),
    );

    const RESOURCE_DIRECTORY: usize = OPTIONAL + 112 + 2 * 8;
    let file = library(&[]);
    let mut bytes = Image::parse(&file)
        .unwrap()
        .flatten()
        .unwrap()
        .bytes()
        .to_vec();
    let start = bytes.len();
    let mut laid_out = Vec::new();
    lay_out(root, start, &mut laid_out);
    let place = [start as u32, laid_out.len() as u32].map(u32::to_le_bytes);
    put(&mut bytes, RESOURCE_DIRECTORY, &place.concat());
    bytes.extend(laid_out);
    let headers = Headers::parse(&bytes).unwrap();
    Resources::of(&bytes, &headers).unwrap().language()
}

fn wide(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().chain([0]);
    units.flat_map(u16::to_le_bytes).collect()
}

fn aligned(mut bytes: Vec<u8>) -> Vec<u8> {
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
}

fn menu(texts: &[&str]) -> Vec<u8> {
    const OPENS_MENU: [u8; 2] = [0x10, 0];
    let mut bytes = vec![0; 4];
    let (first, items) = texts.split_first().unwrap();
    bytes.extend(OPENS_MENU);
    bytes.extend(wide(first));
    for (number, text) in (0x0410_u16..).zip(items) {
        bytes.extend([0, 0]);
        bytes.extend(number.to_le_bytes());
        bytes.extend(wide(text));
    }
    bytes
}

fn extended_menu(texts: &[&str]) -> Vec<u8> {
    let mut bytes = vec![1, 0, 4, 0, 0, 0, 0, 0];
    for text in texts {
        bytes = aligned(bytes);
        bytes.extend([0; 12]);
        bytes.extend([1, 0]);
        bytes.extend(wide(text));
        bytes = aligned(bytes);
        bytes.extend([0; 4]);
    }
    bytes
}

fn dialog(title: &str, texts: &[&str]) -> Vec<u8> {
    const HAS_FONT: u32 = 0x40;
    const BUTTON: [u8; 4] = [0xff, 0xff, 0x80, 0];
    let mut bytes = [HAS_FONT, 0].map(u32::to_le_bytes).concat();
    bytes.extend((texts.len() as u16).to_le_bytes());
    bytes.extend([0; 8 + 2 + 2]);
    bytes.extend(wide(title));
    bytes.extend([9, 0]);
    bytes.extend(wide("ＭＳ Ｐゴシック"));
    for text in texts {
        bytes = aligned(bytes);
        bytes.extend([0; 16]);
        bytes.extend(0x0410_u16.to_le_bytes());
        bytes.extend(BUTTON);
        bytes.extend(wide(text));
        bytes.extend([2, 0, 0x42, 0x30]);
    }
    bytes
}

fn extended_dialog(title: &str, texts: &[&str]) -> Vec<u8> {
    const BUTTON: [u8; 4] = [0xff, 0xff, 0x80, 0];
    let mut bytes = vec![1, 0, 0xff, 0xff];
    bytes.extend([0; 12]);
    bytes.extend((texts.len() as u16).to_le_bytes());
    bytes.extend([0; 8 + 2 + 2]);
    bytes.extend(wide(title));
    for text in texts {
        bytes = aligned(bytes);
        bytes.extend([0; 24]);
        bytes.extend(BUTTON);
        bytes.extend(wide(text));
        bytes.extend([0, 0]);
    }
    bytes
}

fn table(texts: &[&str]) -> Vec<u8> {
    let counted = |text: &&str| {
        let units: Vec<u16> = text.encode_utf16().collect();
        let len = [units.len() as u16];
        let units = len.into_iter().chain(units);
        units.flat_map(u16::to_le_bytes).collect::<Vec<_>>()
    };
    texts.iter().flat_map(counted).collect()
}

#[test]
fn letters_tell_the_language_whatever_the_label_says() {
    let cases: [(&str, Resource, Option<u16>); 12] = [
        (
            "letters against a label that has its own",
            only(TABLE, SIMPLIFIED_CHINESE, table(&["ファイル"])),
            Some(JAPANESE),
        ),
        (
            "label without a region",
            only(TABLE, 0x0011, table(&["保存"])),
            Some(JAPANESE),
        ),
        (
            "label of another region",
            only(TABLE, 0x0c04, table(&["檔案"])),
            Some(TRADITIONAL_CHINESE),
        ),
        (
            "menu",
            only(MENU, ENGLISH, menu(&["ファイル(&F)", "開く", "OK"])),
            Some(JAPANESE),
        ),
        (
            "extended menu",
            only(MENU, ENGLISH, extended_menu(&["파일", "열기"])),
            Some(KOREAN),
        ),
        (
            "dialog",
            only(DIALOG, ENGLISH, dialog("Colour", &["やり直し", "OK"])),
            Some(JAPANESE),
        ),
        (
            "extended dialog",
            only(DIALOG, NEUTRAL, extended_dialog("Файл", &["Открыть"])),
            Some(RUSSIAN),
        ),
        (
            "table",
            only(TABLE, NEUTRAL, table(&["", "ﾓｰｼｮﾝ", ""])),
            Some(JAPANESE),
        ),
        (
            "label among those of the same letters",
            only(TABLE, UKRAINIAN, table(&["Файл"])),
            Some(UKRAINIAN),
        ),
        (
            "letters several languages share",
            only(TABLE, ENGLISH, table(&["文件"])),
            None,
        ),
        (
            "shared letters with a label",
            only(TABLE, SIMPLIFIED_CHINESE, table(&["文件"])),
            Some(SIMPLIFIED_CHINESE),
        ),
        (
            "font of an English dialog",
            only(DIALOG, ENGLISH, dialog("Colour", &["Größe"])),
            None,
        ),
    ];
    for (name, resource, language) in cases {
        assert_eq!(language_of(vec![resource]), language, "{name}");
    }
}

#[test]
fn a_program_in_several_languages_has_none() {
    let localized = Resource {
        kind: MENU,
        languages: vec![
            (ENGLISH, menu(&["File", "Open"])),
            (JAPANESE, menu(&["ファイル", "開く"])),
        ],
    };
    assert_eq!(language_of(vec![localized]), None);

    let names = ["Language", "English", "Deutsch", "Français", "Italiano"];
    let choice = [&names[..], &["Русский", "한국어"]].concat();
    let choice = only(MENU, ENGLISH, menu(&choice));
    assert_eq!(language_of(vec![choice]), None);
}

#[test]
fn half_the_texts_in_english_do_not_hide_the_other_half() {
    let resources = vec![
        only(MENU, ENGLISH, menu(&["File", "Edit", "View"])),
        only(MENU, ENGLISH, menu(&["ファイル", "編集", "モデル"])),
    ];
    assert_eq!(language_of(resources), Some(JAPANESE));
}

#[test]
fn a_labelled_version_speaks_for_a_program_without_texts() {
    let version = || only(VERSION, JAPANESE, Vec::new());
    assert_eq!(language_of(vec![version()]), Some(JAPANESE));

    let texts = only(TABLE, ENGLISH, table(&["Open", "Close", "Save", "Print"]));
    assert_eq!(language_of(vec![version(), texts]), None);
}

#[test]
fn damaged_templates_tell_what_can_be_read() {
    let whole = menu(&["ファイル", "開く"]);
    let cut = whole[..whole.len() - 3].to_vec();
    let resources = vec![
        only(MENU, ENGLISH, cut),
        only(DIALOG, ENGLISH, vec![0xff; 7]),
        only(TABLE, ENGLISH, vec![0xff; 9]),
    ];
    assert_eq!(language_of(resources), Some(JAPANESE));
}
