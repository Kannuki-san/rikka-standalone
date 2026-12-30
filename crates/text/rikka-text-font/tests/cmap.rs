use rikka_text_font::{Font, FontFile, GlyphId, VariantGlyph};

#[test]
fn every_mapping_round_trips_through_lookup() {
    for file in [
        "NotoSansCJK-VF.otf.ttc",
        "Font Awesome 7 Brands-Regular-400.otf",
        "NotoNaskhArabicUI.ttf",
        "NotoColorEmoji.ttf",
    ] {
        let data = rikka_test_fonts::font_bytes(file);
        let font = FontFile::new(&data).unwrap().face(0).unwrap();
        let charmap = font.charmap().unwrap();
        let mut previous = None;
        let mut count = 0;
        charmap.for_each_mapping(|codepoint, glyph| {
            assert!(
                previous.is_none_or(|previous| codepoint > previous),
                "{file} {codepoint:#x}"
            );
            assert!(glyph.0 < font.glyph_count() && glyph != GlyphId::NOTDEF);
            assert_eq!(charmap.map(codepoint), Some(glyph), "{file} {codepoint:#x}");
            previous = Some(codepoint);
            count += 1;
        });
        assert!(count > 300, "{file}");
    }
}

#[test]
fn ideographic_variation_sequences_select_variant_glyphs() {
    let data = rikka_test_fonts::font_bytes("NotoSansCJK-VF.otf.ttc");
    let font = FontFile::new(&data).unwrap().face(0).unwrap();
    let charmap = font.charmap().unwrap();
    let base = charmap.map(0x845B).unwrap();
    let Some(VariantGlyph::Glyph(variant)) = charmap.map_variant(0x845B, 0xE0100) else {
        panic!("U+845B U+E0100 has no variant glyph");
    };
    assert_ne!(variant, base);
    assert_eq!(
        charmap.map_variant(0x845B, 0xE0101),
        Some(VariantGlyph::UseDefault)
    );
    assert_eq!(charmap.map_variant(0x41, 0xE0100), None);
}

#[test]
fn trimmed_mappings_end_at_the_last_codepoint() {
    let mut cmap = rikka_test_fonts::Writer::new();
    cmap.u16(0).u16(1).u16(3).u16(10).u32(12);
    cmap.u16(10).u16(0).u32(36).u32(0).u32(u32::MAX).u32(8);
    for glyph in 1..=8 {
        cmap.u16(glyph);
    }
    let data = crate::support::sfnt(9, &[(b"cmap", cmap.finish())]);
    let charmap = Font::new(&data).unwrap().charmap().unwrap();
    charmap.for_each_mapping(|codepoint, _| panic!("{codepoint:#x} is no codepoint"));
}
