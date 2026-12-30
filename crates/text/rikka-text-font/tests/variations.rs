use rikka_test_fonts::Writer;
use rikka_text_font::{DeltaSetIndex, F2Dot14, Font, ItemVariationStore, Tag};

const WGHT: Tag = Tag::new(b"wght");
const OPSZ: Tag = Tag::new(b"opsz");

#[test]
fn user_values_normalize_and_clamp() {
    let data = rikka_test_fonts::font_bytes("InterVariable.ttf");
    let font = Font::new(&data).unwrap();
    assert_eq!(
        font.location([(WGHT, 900.0)]).coords(),
        [F2Dot14::ZERO, F2Dot14::ONE]
    );
    assert_eq!(
        font.location([(WGHT, 2000.0)]),
        font.location([(WGHT, 900.0)])
    );
    assert_eq!(
        font.location([(WGHT, 100.0)]).coords(),
        [F2Dot14::ZERO, F2Dot14::MINUS_ONE]
    );
    assert_eq!(
        font.location([(OPSZ, 32.0)]).coords(),
        [F2Dot14::ONE, F2Dot14::ZERO]
    );
    assert!(font.location([(Tag::new(b"wdth"), 50.0)]).is_default());
    assert!(font.location([]).is_default());
}

fn fvar_table(axes: &[(&[u8; 4], f32, f32, f32)]) -> Vec<u8> {
    let mut table = Writer::new();
    table
        .u16(1)
        .u16(0)
        .u16(16)
        .u16(2)
        .u16(axes.len() as u16)
        .u16(20)
        .u16(0)
        .u16(axes.len() as u16 * 4 + 4);
    for (tag, min, default, max) in axes {
        table
            .raw(*tag)
            .fixed(*min)
            .fixed(*default)
            .fixed(*max)
            .u16(0)
            .u16(256);
    }
    table.finish()
}

#[test]
fn avar_segment_maps_remap_axis() {
    let mut avar = Writer::new();
    avar.u16(1).u16(0).u16(0).u16(1).u16(4);
    for (from, to) in [(-1.0, -1.0), (0.0, 0.0), (0.5, 0.8), (1.0, 1.0)] {
        avar.i16(F2Dot14::from_f32(from).0)
            .i16(F2Dot14::from_f32(to).0);
    }
    let data = crate::support::sfnt(
        1,
        &[
            (b"fvar", fvar_table(&[(b"wght", 100.0, 400.0, 900.0)])),
            (b"avar", avar.finish()),
        ],
    );
    let font = Font::new(&data).unwrap();
    assert_eq!(font.location([(WGHT, 525.0)]).coord(0), F2Dot14(6554));
    assert_eq!(
        font.location([(WGHT, 650.0)]).coord(0),
        F2Dot14::from_f32(0.8)
    );
    assert_eq!(
        font.location([(WGHT, 775.0)]).coord(0),
        F2Dot14::from_f32(0.9)
    );
    assert_eq!(
        font.location([(WGHT, 250.0)]).coord(0),
        F2Dot14::from_f32(-0.5)
    );
    assert_eq!(font.location([(WGHT, 900.0)]).coord(0), F2Dot14::ONE);
}

#[test]
fn repeated_variation_data_is_not_scaled_without_end() {
    const SETS: u16 = 1024;
    let regions_at = 8 + usize::from(SETS) * 4;
    let data_at = regions_at + 4;
    let mut store = Writer::new();
    store.u16(1).u32(regions_at as u32).u16(SETS);
    for _ in 0..SETS {
        store.u32(data_at as u32);
    }
    store.u16(0).u16(1);
    store.u16(1).u16(0).u16(u16::MAX);
    store
        .raw(&vec![0; usize::from(u16::MAX) * 2])
        .raw(&vec![1; usize::from(u16::MAX)]);
    let data = store.finish();

    let store = ItemVariationStore::new(&data).unwrap();
    let scalars = store.fixed_scalars(&[F2Dot14::ONE]);
    let delta = |outer| store.delta_fixed(&scalars, DeltaSetIndex { outer, inner: 0 });
    assert_eq!(delta(0), i32::from(u16::MAX));
    assert_eq!(delta(SETS - 1), 0);
}
