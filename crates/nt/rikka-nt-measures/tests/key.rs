use rikka_nt_measures::key::{state_word, state_word_now};

#[test]
fn a_held_key_shows_in_both_bytes_of_its_state() {
    let cases: [(u8, u16, u16); 5] = [
        (0x00, 0x0000, 0x0000),
        (0x01, 0x0001, 0x0000),
        (0x80, 0xff80, 0x8000),
        (0x81, 0xff81, 0x8000),
        (0xc1, 0xff81, 0x8000),
    ];
    for (state, word, word_now) in cases {
        assert_eq!(state_word(state).cast_unsigned(), word, "{state:#x}");
        assert_eq!(
            state_word_now(state).cast_unsigned(),
            word_now,
            "{state:#x}"
        );
    }
}
