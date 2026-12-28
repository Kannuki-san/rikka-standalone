use rikka_nt_com::Guid;
use rikka_nt_media::registration::filter_data;

const VIDEO: Guid = Guid::new("73646976-0000-0010-8000-00aa00389b71");
const AVC1: Guid = Guid::new("31435641-0000-0010-8000-00aa00389b71");
const NV12: Guid = Guid::new("3231564e-0000-0010-8000-00aa00389b71");

fn words(bytes: &[u8]) -> Vec<u32> {
    let (words, _) = bytes.as_chunks::<4>();
    words.iter().map(|word| u32::from_le_bytes(*word)).collect()
}

#[test]
fn a_filter_is_described_by_its_pins_and_their_types() {
    let data = filter_data(0x60_0000, &[(VIDEO, AVC1)], &[(VIDEO, NV12)]);
    let (head, guids) = data.split_at(96);
    let of = |letters: &[u8; 4]| u32::from_le_bytes(*letters);
    assert_eq!(
        words(head),
        [
            [2, 0x60_0000, 2, 0].as_slice(),
            &[of(b"0pi3"), 0, 0, 1, 0, 0],
            &[of(b"0ty3"), 0, 96, 112],
            &[of(b"1pi3"), 8, 0, 1, 0, 0],
            &[of(b"0ty3"), 0, 96, 128],
        ]
        .concat()
    );
    assert_eq!(guids, [VIDEO.0, AVC1.0, NV12.0].concat());
}
