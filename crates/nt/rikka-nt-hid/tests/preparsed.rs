use rikka_nt_hid::{Descriptor, Kind, REPORT_DESCRIPTOR, REPORT_LEN};

const HEADER_LEN: usize = 44;
const CAP_LEN: usize = 104;
const NODE_LEN: usize = 16;

fn half(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

#[test]
fn gamepad_has_the_caps_of_xusb() {
    let descriptor = Descriptor::read(&REPORT_DESCRIPTOR);
    let bytes = descriptor.preparsed();
    assert_eq!(&bytes[..8], b"HidP KDR");
    assert_eq!(descriptor.usage(), (1, 5));
    assert_eq!(descriptor.report_len(Kind::Input), REPORT_LEN);
    assert_eq!(descriptor.report_len(Kind::Output), 0);
    let count = usize::from(half(&bytes, 18));
    assert_eq!(count, 7, "five axes, the buttons and the hat");
    assert_eq!(half(&bytes, 22), REPORT_LEN as u16);
    let nodes = usize::from(half(&bytes, 42));
    assert_eq!(nodes, 4);
    assert_eq!(bytes.len(), HEADER_LEN + count * CAP_LEN + nodes * NODE_LEN);

    let buttons = &bytes[HEADER_LEN + 5 * CAP_LEN..][..CAP_LEN];
    assert_eq!(half(buttons, 0), 9);
    assert_eq!([half(buttons, 60), half(buttons, 62)], [1, 10]);
    assert_eq!(half(buttons, 8), 11, "behind the number and five axes");
    let hat = &bytes[HEADER_LEN + 6 * CAP_LEN..][..CAP_LEN];
    assert_eq!((hat[3], half(hat, 60)), (2, 0x39));
}

#[test]
fn numbered_reports_keep_their_own_lengths() {
    const BYTES: [u8; 34] = [
        0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x85, 0x01, 0x09, 0x30, 0x15, 0x81, 0x25, 0x7f, 0x75,
        0x08, 0x95, 0x02, 0x81, 0x06, 0x85, 0x02, 0x09, 0x31, 0x95, 0x05, 0x91, 0x02, 0x09, 0x32,
        0xb1, 0x02, 0xc0, 0x00,
    ];
    let descriptor = Descriptor::read(&BYTES);
    assert!(descriptor.has_numbers());
    assert_eq!(descriptor.report_len(Kind::Input), 3);
    assert_eq!(descriptor.report_len(Kind::Output), 6);
    assert_eq!(descriptor.report_len(Kind::Feature), 6);
}
