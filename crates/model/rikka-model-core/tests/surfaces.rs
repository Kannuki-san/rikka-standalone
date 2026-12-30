use rikka_model_core::ToonSurface;

#[test]
fn names_that_mention_the_head_keep_the_part_they_name_first() {
    for (name, surface) in [
        ("Head", ToonSurface::Face),
        ("Hair_Head", ToonSurface::Hair),
        ("Head_Ear", ToonSurface::Skin),
        ("Head Accessory", ToonSurface::Cloth),
        ("Expression", ToonSurface::Blush),
    ] {
        assert_eq!(ToonSurface::classify(name, None), surface, "{name}");
    }
}
