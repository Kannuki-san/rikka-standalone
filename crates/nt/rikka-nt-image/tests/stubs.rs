use rikka_nt_image::{Image, STUB_LEN, redirected_stub};

use crate::support::{TEXT, library, stub};

#[test]
fn only_stubs_are_system_calls() {
    let file = library(&[
        ("NtClose", stub(0x0f)),
        ("NtOpenFile", stub(0x33)),
        ("RtlHelper", vec![0x90; STUB_LEN]),
    ]);
    let flat = Image::parse(&file).unwrap().flatten().unwrap();
    let calls = flat.system_calls().unwrap();
    let found: Vec<_> = calls
        .iter()
        .map(|call| (call.name, call.number, call.address))
        .collect();
    assert_eq!(
        found,
        [("NtClose", 0x0f, TEXT), ("NtOpenFile", 0x33, TEXT + 32)]
    );

    assert_eq!(flat.stubs(), [(TEXT, 0x0f), (TEXT + 32, 0x33)]);

    let exports = flat.exports().unwrap();
    assert_eq!(exports.find("RtlHelper").unwrap(), Some(TEXT + 64));
    assert_eq!(exports.find("RtlMissing").unwrap(), None);
}

#[test]
fn redirected_stub_keeps_its_number() {
    let code = redirected_stub(0x1004, 0x7ffe_1000);
    assert_eq!(code[..8], stub(0x1004)[..8]);
    assert_eq!(code[8..15], [0xff, 0x24, 0x25, 0x00, 0x10, 0xfe, 0x7f]);
    assert_eq!(code[16..], stub(0x1004)[16..], "hooks return there");

    let mut flat = Image::parse(&library(&[("NtClose", stub(0x0f))]))
        .unwrap()
        .flatten()
        .unwrap();
    flat.patch(TEXT, &redirected_stub(0x0f, 0x7ffe_1000))
        .unwrap();
    assert_eq!(flat.system_calls().unwrap()[0].number, 0x0f);
}
