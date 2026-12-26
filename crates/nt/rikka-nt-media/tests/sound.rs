use rikka_nt_media::sound::{AacDescription, SampleFormat, aac_configuration, interleave};

#[test]
fn channels_lie_side_by_side() {
    let bytes = interleave(&[&[0.5, -1.0], &[2.0, 0.0]], 2, SampleFormat::Pcm16);
    let samples: Vec<_> = bytes
        .as_chunks()
        .0
        .iter()
        .map(|sample| i16::from_le_bytes(*sample))
        .collect();
    assert_eq!(samples, [16384, 32767, -32768, 0]);
}

#[test]
fn more_channels_are_mixed_without_getting_louder() {
    let full: [&[f32]; 6] = [&[1.0]; 6];
    let bytes = interleave(&full, 2, SampleFormat::Float);
    let samples: Vec<_> = bytes
        .as_chunks()
        .0
        .iter()
        .map(|sample| f32::from_le_bytes(*sample))
        .collect();
    assert_eq!(samples.len(), 2);
    assert!(samples.iter().all(|sample| (sample - 1.0).abs() < 1e-6));
}

#[test]
fn aac_is_described_as_its_standard_says() {
    assert_eq!(aac_configuration(44_100, 2), [0x12, 0x10]);
    assert_eq!(aac_configuration(48_000, 6), [0x11, 0xb0]);
    let described = [0, 0, 0x29, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x12, 0x10];
    let read = AacDescription::read(&described);
    assert_eq!(read.payload, 0);
    assert_eq!(read.configuration, [0x12, 0x10]);
}
