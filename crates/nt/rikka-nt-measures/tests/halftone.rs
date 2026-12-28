use rikka_nt_measures::halftone::cube;

const PLAIN: [u16; 3] = [10_000; 3];

#[test]
fn a_cube_goes_from_black_to_white_in_even_steps() {
    let colors = cube([6, 6, 6], PLAIN);
    assert_eq!(colors.len(), 216);
    assert_eq!(colors[0], [0, 0, 0]);
    assert_eq!(colors[1], [51, 0, 0]);
    assert_eq!(colors[6], [0, 51, 0]);
    assert_eq!(colors[215], [255, 255, 255]);
    assert_eq!(cube([8, 8, 4], PLAIN).len(), 256);
}

#[test]
fn a_larger_gamma_makes_the_steps_between_lighter() {
    let lighter = cube([3, 3, 3], [20_000, 10_000, 10_000]);
    assert_eq!(lighter[1], [180, 0, 0]);
    assert_eq!(lighter[3], [0, 128, 0]);
}
