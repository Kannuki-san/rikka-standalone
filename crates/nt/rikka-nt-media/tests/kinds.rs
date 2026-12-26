use rikka_nt_com::Guid;
use rikka_nt_media::kinds::{Kind, Pictures};

const NV12: Guid = Guid::new("3231564e-0000-0010-8000-00aa00389b71");
const AVC1: Guid = Guid::new("31435641-0000-0010-8000-00aa00389b71");
const OPEN: Guid = Guid([0; 16]);

const FILM: Pictures<'_> = Pictures {
    subtype: NV12,
    size: (640, 360),
    duration: 166_667,
    bits: 12,
    len: 640 * 360 * 3 / 2,
    coded: None,
};

#[test]
fn every_description_of_pictures_is_read_as_it_was_made() {
    const HEADER: [u8; 4] = [0, 2, 0x67, 0x64];
    let coded = Pictures {
        subtype: AVC1,
        coded: Some((&HEADER, 4)),
        ..FILM
    };
    for (given, header, prefix_len) in [(FILM, &[][..], 0), (coded, &HEADER[..], 4)] {
        for kind in Kind::of_pictures(&given) {
            let block = kind.pictures().expect("it describes pictures");
            assert_eq!((block.room, block.visible), (given.size, given.size));
            assert_eq!(block.duration, given.duration);
            assert_eq!((&block.header[..], block.prefix_len), (header, prefix_len));
            assert_eq!(kind.wave(), None);
        }
    }
}

#[test]
fn a_part_of_the_picture_is_seen_where_the_description_says_so() {
    const RIGHT_AT: usize = 8;
    let [mut kind, _] = Kind::of_pictures(&FILM).try_into().expect("two ways");
    kind.block[RIGHT_AT..RIGHT_AT + 4].copy_from_slice(&600_u32.to_le_bytes());
    let block = kind.pictures().expect("it describes pictures");
    assert_eq!((block.room, block.visible), ((640, 360), (600, 360)));
}

#[test]
fn sound_is_read_as_it_was_made() {
    let kind = Kind::of_sound(0xff, 2, 48_000, 0, &[0x11, 0x90]);
    let block = kind.wave().expect("it describes sound");
    assert_eq!((block.channels, block.rate), (2, 48_000));
    assert_eq!(block.extra, [0x11, 0x90]);
    assert_eq!(kind.pictures(), None);
}

#[test]
fn an_unfinished_block_describes_nothing() {
    for mut kind in Kind::of_pictures(&FILM) {
        kind.block.truncate(52);
        assert_eq!(kind.pictures(), None);
    }
}

#[test]
fn what_is_left_open_fits_everything() {
    let kind = Kind::of_sound(1, 2, 44_100, 16, &[]);
    let open = Kind {
        subtype: OPEN,
        format: OPEN,
        ..kind.clone()
    };
    assert!(kind.is_wanted_by(&open));
    assert!(!open.is_wanted_by(&kind));
}
