use rikka_image::{Error, Image, read};

fn chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut checked = kind.to_vec();
    checked.extend_from_slice(body);
    let mut out = (body.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(&checked);
    out.extend_from_slice(&rikka_deflate::crc32(&checked).to_be_bytes());
    out
}

fn png(width: u32, height: u32, raw: &[u8]) -> Vec<u8> {
    let mut header = width.to_be_bytes().to_vec();
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut data = Vec::new();
    rikka_deflate::Deflater::new(rikka_deflate::Level::Best).zlib(raw, &mut data);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(chunk(b"IHDR", &header));
    out.extend(chunk(b"IDAT", &data));
    out.extend(chunk(b"IEND", &[]));
    out
}

#[test]
fn png_checksums_bombs_and_giant_headers_are_refused() {
    let honest = png(2, 2, &[0; 18]);
    assert!(Image::from_bytes(&honest).is_ok());

    let mut wrong_sum = honest.clone();
    let data_at = 8 + 25 + 8;
    wrong_sum[data_at + 3] ^= 0x20;
    assert!(matches!(
        Image::from_bytes(&wrong_sum),
        Err(Error::Decoding(_))
    ));

    let bomb = png(2, 2, &vec![0; 32 << 20]);
    assert!(bomb.len() < 64 << 10);
    assert!(matches!(Image::from_bytes(&bomb), Err(Error::Decoding(_))));

    let giant = png(40_000, 40_000, &[0; 64]);
    assert!(matches!(
        Image::from_bytes(&giant),
        Err(Error::LimitsExceeded(_))
    ));
    assert!(matches!(
        read(&giant).no_alloc_limit().decode(),
        Err(Error::Decoding(_))
    ));
}

#[test]
fn pictures_whose_size_in_bytes_overflows_are_refused() {
    const WINDOW: &[u8] = b"displayWindow\0box2i\0\x10\0\0\0";
    let mut picture = std::fs::read("tests/fixtures/half.exr").unwrap();
    let at = picture
        .windows(WINDOW.len())
        .position(|window| window == WINDOW)
        .unwrap();
    let last = (1 << 30) - 1;
    let window = [0, 0, last, last].map(i32::to_le_bytes);
    picture[at + WINDOW.len()..][..16].copy_from_slice(window.as_flattened());
    for limited in [read(&picture), read(&picture).no_alloc_limit()] {
        let refused = limited.decode();
        assert!(
            matches!(refused, Err(Error::LimitsExceeded(_))),
            "{refused:?}"
        );
    }
}

#[test]
fn bytes_after_an_animation_are_passed_over() {
    let whole = std::fs::read("tests/fixtures/animated.jxl").unwrap();
    let frames = read(&whole).animation().unwrap().frame_count();
    let boxed = |parts: &[Vec<u8>]| {
        let mut file = atom(b"JXL ", b"\r\n\x87\n");
        file.extend(atom(b"ftyp", b"jxl \0\0\0\0jxl "));
        file.extend(parts.concat());
        file
    };
    let (first, second) = whole.split_at(whole.len() / 2);
    let files = [
        whole.clone(),
        boxed(&[atom(b"jxlc", &whole)]),
        boxed(&[
            atom(b"jxlp", &[&[0, 0, 0, 0], first].concat()),
            atom(b"jxlp", &[&[0x80, 0, 0, 1], second].concat()),
        ]),
    ];
    let endless = b"\0\0\0\0free\0";
    for (file, trailing) in [
        (0, &b"\0"[..]),
        (0, b"\xFF"),
        (0, b"\0\0\0\x0CJXL"),
        (0, b"trailing"),
        (1, b""),
        (1, endless),
        (2, b""),
        (2, endless),
    ] {
        let longer = [&files[file], trailing].concat();
        let animation = read(&longer).animation().unwrap();
        assert_eq!(animation.frame_count(), frames, "{file} {trailing:?}");
    }
}

fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = (body.len() as u32 + 8).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

fn avif_located_by(locations: &[u8], padding: usize) -> Vec<u8> {
    let entry = [&[2, 0, 0, 0, 0, 1, 0, 0][..], b"av01\0"].concat();
    let items = [&[0, 0, 0, 0, 0, 1][..], &atom(b"infe", &entry)].concat();
    let size = [[0u8, 0, 0, 0], [0, 0, 0, 8], [0, 0, 0, 8]].concat();
    let properties = [atom(b"ispe", &size), atom(b"av1C", &[0x81, 0, 0, 0])].concat();
    let associations = [0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 2, 1, 2];
    let described = [atom(b"ipco", &properties), atom(b"ipma", &associations)].concat();
    let meta = [
        vec![0; 4],
        atom(b"pitm", &[0, 0, 0, 0, 0, 1]),
        atom(b"iinf", &items),
        atom(b"iprp", &described),
        atom(b"iloc", locations),
    ]
    .concat();
    [
        atom(b"ftyp", b"avif\0\0\0\0avifmif1"),
        atom(b"meta", &meta),
        atom(b"mdat", &vec![0; padding]),
    ]
    .concat()
}

#[test]
fn heif_items_cannot_claim_more_than_the_file_holds() {
    const ITEMS: u32 = 200_000;
    const EXTENTS: u16 = 60_000;
    let mut unsized_extents = vec![2, 0, 0, 0, 0, 0];
    unsized_extents.extend_from_slice(&ITEMS.to_be_bytes());
    for item in 0..ITEMS {
        unsized_extents.extend_from_slice(&item.to_be_bytes());
        unsized_extents.extend_from_slice(&[0; 4]);
        unsized_extents.extend_from_slice(&u16::MAX.to_be_bytes());
    }
    let mut overlapping = vec![0, 0, 0, 0, 0x40, 0, 0, 1, 0, 1, 0, 0];
    overlapping.extend_from_slice(&EXTENTS.to_be_bytes());
    overlapping.extend(std::iter::repeat_n(0, usize::from(EXTENTS) * 4));

    for (name, locations) in [("unsized", unsized_extents), ("overlapping", overlapping)] {
        let file = avif_located_by(&locations, 4 << 20);
        let decoded = read(&file).decode();
        assert!(
            matches!(&decoded, Err(Error::Decoding(problem)) if problem.contains("extents")),
            "{name}: {decoded:?}"
        );
    }
}

#[test]
fn heif_grid_of_endlessly_described_tiles_is_read_at_once() {
    const SIDE: u16 = 255;
    const DESCRIPTIONS: u32 = 20_000;
    let entry = |item: u8, kind: &[u8; 4]| {
        atom(
            b"infe",
            &[&[2, 0, 0, 0, 0, item, 0, 0][..], kind, b"\0"].concat(),
        )
    };
    let items = [
        &[0, 0, 0, 0, 0, 2][..],
        &entry(1, b"grid"),
        &entry(2, b"av01"),
    ]
    .concat();
    let mut tiles = [[0, 1], (SIDE * SIDE).to_be_bytes()].concat();
    tiles.extend([0, 2].repeat(usize::from(SIDE * SIDE)));
    let properties = [
        atom(b"free", &[]),
        atom(b"av1C", &[0x81, 0, 0, 0]),
        atom(b"ispe", &[0, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0, 8]),
    ]
    .concat();
    let mut associations = [&[0; 4][..], &DESCRIPTIONS.to_be_bytes()].concat();
    for index in 1..=DESCRIPTIONS {
        associations.extend([0, 2, 255]);
        associations.extend([1; 253]);
        associations.extend(match index == DESCRIPTIONS {
            true => [2, 3],
            false => [1, 1],
        });
    }
    let described = [atom(b"ipco", &properties), atom(b"ipma", &associations)].concat();
    let side = (SIDE * 8).to_be_bytes();
    let descriptor = [&[0, 0, 254, 254][..], &side, &side].concat();
    let meta = [
        vec![0; 4],
        atom(b"pitm", &[0, 0, 0, 0, 0, 1]),
        atom(b"iinf", &items),
        atom(b"iref", &[&[0; 4][..], &atom(b"dimg", &tiles)].concat()),
        atom(b"iprp", &described),
        atom(
            b"iloc",
            &[
                1, 0, 0, 0, 0x44, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 8,
            ],
        ),
        atom(b"idat", &descriptor),
    ]
    .concat();
    let file = [atom(b"ftyp", b"avif\0\0\0\0avifmif1"), atom(b"meta", &meta)].concat();

    let begun = std::time::Instant::now();
    let probed = read(&file).probe();
    assert!(probed.is_err(), "{probed:?}");
    assert!(begun.elapsed() < std::time::Duration::from_secs(5));
}

fn radiance(width: usize, pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut out = format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X {width}\n").into_bytes();
    out.extend(pixels.iter().flatten());
    out
}

#[test]
fn radiance_runs_fill_their_count_and_empty_runs_are_refused() {
    const PIXEL: [u8; 4] = [64, 32, 16, 129];
    const RUN: [u8; 3] = [1, 1, 1];
    let run = |count: u8| [RUN[0], RUN[1], RUN[2], count];
    let empty_runs = [[PIXEL].as_slice(), &[run(0); 1024]].concat();
    let cases: [(&str, usize, Vec<[u8; 4]>, bool); 5] = [
        ("short run", 4, vec![PIXEL, run(3)], true),
        (
            "run continued in higher digits",
            300,
            vec![PIXEL, run(1), run(2)],
            true,
        ),
        (
            "runs past the scanline end",
            40,
            vec![PIXEL, run(255), run(255), run(255), run(255)],
            true,
        ),
        ("empty run", 4, vec![PIXEL, run(0), run(3)], false),
        ("many empty runs", 4, empty_runs, false),
    ];
    for (name, width, pixels, decodes) in cases {
        let decoded = read(radiance(width, &pixels)).decode();
        if !decodes {
            assert!(
                matches!(decoded, Err(Error::Decoding(_))),
                "{name}: {decoded:?}"
            );
            continue;
        }
        let image = decoded.unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(image.width() as usize, width, "{name}");
        let samples = image.rgba32f();
        let (texels, _) = samples.as_chunks::<4>();
        assert!(texels.iter().all(|texel| *texel == texels[0]), "{name}");
        assert_eq!(texels[0], [0.5, 0.25, 0.125, 1.0], "{name}");
    }
}
