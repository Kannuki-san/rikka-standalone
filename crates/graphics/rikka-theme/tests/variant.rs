use rikka_theme::Variant;
use rikka_types::Color;

#[test]
fn a_variant_follows_the_brightness_of_its_ground() {
    let cases = [
        (Color::BLACK, Variant::Dark),
        (Color::rgb(0.3, 0.3, 0.35), Variant::Dark),
        (Color::rgb(0.8, 0.8, 0.7), Variant::Light),
        (Color::WHITE, Variant::Light),
    ];
    for (ground, expected) in cases {
        assert_eq!(Variant::of_ground(ground), expected, "{ground:?}");
    }
}
