use rikka_nt_media::picture::{PixelFormat, Planes};

const CODED: (usize, usize) = (4, 4);

fn picture(planes: &Planes<'_>, format: PixelFormat) -> Vec<u8> {
    let mut bytes = vec![0xee; format.len(CODED)];
    let put = |at: usize, piece: &[u8]| -> Result<(), ()> {
        bytes[at..at + piece.len()].copy_from_slice(piece);
        Ok(())
    };
    planes.write(format, CODED, put).unwrap();
    bytes
}

#[test]
fn every_format_holds_the_picture_and_continues_its_edges() {
    let planes = Planes {
        luma: &[1, 2, 3, 9, 4, 5, 6, 9, 7, 8, 9, 9],
        chroma: [&[10, 20, 0, 30, 40, 0], &[50, 60, 0, 70, 80, 0]],
        strides: [4, 3],
        size: (3, 3),
        depth: 8,
    };
    let luma = [1, 2, 3, 3, 4, 5, 6, 6, 7, 8, 9, 9, 7, 8, 9, 9];
    let blue = [10, 20, 30, 40];
    let red = [50, 60, 70, 80];
    let mixed = [10, 50, 20, 60, 30, 70, 40, 80];
    let expected = [
        (PixelFormat::Nv12, [&luma[..], &mixed].concat()),
        (PixelFormat::I420, [&luma[..], &blue, &red].concat()),
        (PixelFormat::Yv12, [&luma[..], &red, &blue].concat()),
        (
            PixelFormat::Yuy2,
            vec![
                1, 10, 2, 50, 3, 20, 3, 60, 4, 10, 5, 50, 6, 20, 6, 60, 7, 30, 8, 70, 9, 40, 9, 80,
                7, 30, 8, 70, 9, 40, 9, 80,
            ],
        ),
        (
            PixelFormat::P010,
            [&luma[..], &mixed]
                .concat()
                .iter()
                .flat_map(|sample| [0, *sample])
                .collect(),
        ),
    ];
    for (format, bytes) in expected {
        assert_eq!(picture(&planes, format), bytes, "{format:?}");
    }
}

#[test]
fn deep_samples_keep_their_upper_bits() {
    let samples = |values: &[u16]| -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    };
    let luma = samples(&[0x3ff; 16]);
    let blue = samples(&[0x200; 4]);
    let red = samples(&[0x101; 4]);
    let planes = Planes {
        luma: &luma,
        chroma: [&blue, &red],
        strides: [8, 4],
        size: CODED,
        depth: 10,
    };
    let narrow = picture(&planes, PixelFormat::Nv12);
    assert_eq!(narrow[0], 0xff);
    assert_eq!(narrow[16..18], [0x80, 0x40]);
    let wide = picture(&planes, PixelFormat::P010);
    assert_eq!(wide[..2], 0xffc0u16.to_le_bytes());
    assert_eq!(wide[32..36], samples(&[0x8000, 0x4040])[..]);
}
