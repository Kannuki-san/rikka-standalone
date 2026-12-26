use rikka_nt_etl::{Enabled, Event, Extra, HEAD_LEN, Wish, Writer};

const WRITER: Writer = Writer {
    process: 1,
    thread: 2,
    is_narrow: false,
};

fn event(level: u8, keyword: u64) -> Event {
    let mut head = [0; HEAD_LEN];
    head[0x2c] = level;
    head[0x30..0x38].copy_from_slice(&keyword.to_le_bytes());
    Event::new(head, [9; 16], WRITER, &[], b"data").unwrap()
}

#[test]
fn an_event_tells_its_length_origin_and_time() {
    let bytes = event(4, 0x10).at(0x0102);
    assert_eq!(bytes.len(), HEAD_LEN + 4);
    assert_eq!(bytes[..6], [0x54, 0, 0x13, 0xc0, 0x40, 0]);
    assert_eq!(bytes[8..18], [2, 0, 0, 0, 1, 0, 0, 0, 2, 1]);
    assert_eq!(bytes[0x18..0x28], [9; 16]);
    assert_eq!(&bytes[HEAD_LEN..], b"data");
}

#[test]
fn an_event_that_is_too_long_is_none() {
    let long = [0; 0x1_0000];
    assert!(Event::new([0; HEAD_LEN], [0; 16], WRITER, &[], &long).is_none());
}

#[test]
fn extras_follow_the_header_and_link_to_each_other() {
    let extras: [(Extra, &[u8]); 2] =
        [(Extra::RelatedActivity, &[7; 16]), (Extra::Schema, &[8; 5])];
    let event = Event::new([0; HEAD_LEN], [0; 16], WRITER, &extras, b"x").unwrap();
    let bytes = event.at(0);
    assert_eq!(bytes[4], 0x41);
    let (first, rest) = bytes[HEAD_LEN..].split_at(24);
    assert_eq!(first[..8], [24, 0, 1, 0, 1, 0, 16, 0]);
    assert_eq!(first[8..], [7; 16]);
    assert_eq!(rest[..8], [16, 0, 11, 0, 0, 0, 5, 0]);
    assert_eq!(rest[8..], [8, 8, 8, 8, 8, 0, 0, 0, b'x']);
}

fn wish(level: u8, properties: u8, any_of: u8, all_of: u8) -> Enabled {
    let mut bytes = [0; Enabled::LEN];
    for (at, value) in [
        (0, 1),
        (4, level),
        (8, properties),
        (0x10, any_of),
        (0x18, all_of),
    ] {
        bytes[at] = value;
    }
    match Wish::read(&bytes) {
        Some(Wish::Enable(enabled)) => enabled,
        other => panic!("{other:?}"),
    }
}

#[test]
fn only_wanted_events_pass() {
    for (enabled, level, keyword, expected) in [
        (wish(0, 0, 0, 0), 5, 0, true),
        (wish(0, 0, 0, 0), 5, 1 << 63, true),
        (wish(3, 0, 0, 0), 4, 0, false),
        (wish(4, 0, 0, 0), 4, 0, true),
        (wish(4, 0x10, 0, 0), 4, 0, false),
        (wish(4, 0, 0x1, 0), 4, 0x2, false),
        (wish(4, 0, 0x3, 0), 4, 0x2, true),
        (wish(4, 0, 0x3, 0x4), 4, 0x2, false),
        (wish(4, 0, 0x3, 0x4), 4, 0x6, true),
        (wish(4, 0, 0x3, 0x4), 4, 0, true),
    ] {
        let passes = enabled.wants(&event(level, keyword));
        assert_eq!(passes, expected, "{enabled:?} {level} {keyword:#x}");
    }
}

#[test]
fn a_wish_survives_its_layout() {
    let enabled = wish(5, 1, 0x78, 1);
    for wish in [Wish::Disable, Wish::Enable(enabled), Wish::Capture(enabled)] {
        assert_eq!(Wish::read(&wish.bytes(0x103)), Some(wish));
    }
    assert_eq!(Wish::Enable(enabled).bytes(0x103)[6..8], [3, 1]);
    assert_eq!(Wish::read(&[9; Enabled::LEN]), None);
}

#[test]
fn joined_wishes_leave_nothing_out() {
    let (one, other) = (wish(2, 0x10, 1, 3), wish(4, 0, 2, 2));
    let joined = one.joined(other);
    assert_eq!((joined.level, joined.any_of, joined.all_of), (4, 3, 2));
    assert!(joined.wants(&event(4, 0)));
}
