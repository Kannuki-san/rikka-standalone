use rikka_nt_media::avc::{configuration, units};

const UNITS: [u8; 12] = [0, 5, 0x67, 0x64, 0, 0x1f, 0xac, 0, 3, 0x68, 0xee, 0x3c];
const RECORD: [u8; 19] = [
    1, 0x64, 0, 0x1f, 0xff, 0xe1, 0, 5, 0x67, 0x64, 0, 0x1f, 0xac, 1, 0, 3, 0x68, 0xee, 0x3c,
];

#[test]
fn units_and_the_record_of_containers_say_the_same() {
    assert_eq!(configuration(&UNITS, 4).as_deref(), Some(&RECORD[..]));
    assert_eq!(units(&RECORD), Some((UNITS.to_vec(), 4)));
}

#[test]
fn what_is_cut_off_is_no_description() {
    assert_eq!(configuration(&UNITS[..4], 4), None);
    assert_eq!(configuration(&UNITS[7..], 4), None);
    assert_eq!(units(&RECORD[..RECORD.len() - 1]), None);
    assert_eq!(units(&[]), None);
}
