use rikka_nt_etl::{Buffer, BufferKind, HEADER_LEN};

fn half(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[test]
fn a_buffer_takes_events_until_it_is_full() {
    let mut buffer = Buffer::new(BufferKind::Events, HEADER_LEN + 24, 3);
    assert!(buffer.is_empty());
    assert!(buffer.push(&[1; 10]));
    assert!(!buffer.push(&[2; 9]));
    assert!(buffer.push(&[3; 8]));
    assert!(!buffer.push(&[4; 1]));
    let bytes = buffer.finish(7, 0x1234);
    assert_eq!(bytes.len(), HEADER_LEN + 24);
    assert_eq!(half(&bytes, 0) as usize, bytes.len());
    assert_eq!(half(&bytes, 0x30) as usize, HEADER_LEN + 24);
    assert_eq!(half(&bytes, 0x18), 7);
    assert_eq!(bytes[0x2a], 3);
    assert_eq!(bytes[HEADER_LEN..HEADER_LEN + 10], [1; 10]);
    assert_eq!(bytes[HEADER_LEN + 10..HEADER_LEN + 16], [0; 6]);
    assert_eq!(bytes[HEADER_LEN + 16..], [3; 8]);
}

#[test]
fn what_is_left_of_a_buffer_is_no_event() {
    let mut buffer = Buffer::new(BufferKind::Events, HEADER_LEN + 32, 1);
    assert!(buffer.push(&[5; 8]));
    let bytes = buffer.finish(0, 0);
    assert_eq!(bytes[HEADER_LEN + 8..], [0xff; 24]);
}
