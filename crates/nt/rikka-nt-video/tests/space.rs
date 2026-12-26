use rikka_nt_video::{
    Conversion, Depth, Light, Matrix, Primaries, Range, Signal, Space, Transfer, Tuning,
};

fn near(got: [f32; 3], wanted: [f32; 3]) -> bool {
    got.iter()
        .zip(wanted)
        .all(|(got, wanted)| (got - wanted).abs() < 0.5)
}

fn converted(from: (Space, Depth), to: (Space, Depth), color: [f32; 3]) -> [f32; 3] {
    Conversion::new(from, to, &Tuning::default(), Light::default()).apply(color)
}

#[test]
fn colours_have_the_numbers_the_standards_say() {
    let codes = |codes: [f32; 3]| codes.map(|code| code / 255.0);
    let cases = [
        (8, [16.0, 128.0, 128.0], [0.0, 0.0, 0.0]),
        (8, [235.0, 128.0, 128.0], [255.0, 255.0, 255.0]),
        (8, [63.0, 102.0, 240.0], [255.0, 0.0, 0.0]),
        (6, [81.0, 90.0, 240.0], [255.0, 0.0, 0.0]),
        (6, [145.0, 54.0, 34.0], [0.0, 255.0, 0.0]),
        (7, [255.0, 128.0, 128.0], [255.0, 255.0, 255.0]),
        (10, [235.0, 128.0, 128.0], [255.0, 255.0, 255.0]),
    ];
    for (number, yuv, rgb) in cases {
        let space = Space::from_number(number).unwrap();
        let from = (space, Depth::Eight);
        let to = (Space::RGB, Depth::Eight);
        let got = converted(from, to, codes(yuv)).map(|value| value * 255.0);
        let got = got.map(|value| value.clamp(0.0, 255.0));
        assert!(
            got.iter()
                .zip(rgb)
                .all(|(got, wanted)| (got - wanted).abs() < 1.8),
            "{number}: {yuv:?} is {got:?}"
        );
        let back = converted(to, from, codes(rgb)).map(|value| value * 255.0);
        assert!(near(back, yuv), "{number}: {rgb:?} is {back:?}");
    }
}

#[test]
fn deeper_numbers_mean_the_same() {
    let space = Space::from_number(13).unwrap();
    let white = [940.0, 512.0, 512.0];
    let shifted = white.map(|code: f32| code * 64.0 / 65535.0);
    let plain = white.map(|code: f32| code / 1023.0);
    let to = (space.fitting(false), Depth::Real);
    for (depth, color) in [(Depth::Sixteen, shifted), (Depth::Ten, plain)] {
        let got = converted((space, depth), to, color);
        assert!(
            got.iter().all(|value| (value - 1.0).abs() < 1e-3),
            "{got:?}"
        );
    }
}

#[test]
fn flags_of_older_programs_name_the_same_spaces() {
    let bt709 = Space::from_flags(1 << 2, true);
    assert_eq!(Some(bt709), Space::from_number(8));
    assert_eq!(Some(Space::from_flags(0, true)), Space::from_number(6));
    assert_eq!(Some(Space::from_flags(2 << 4, true)), Space::from_number(7));
    assert_eq!(Space::from_flags(0, false), Space::RGB);
    assert_eq!(
        Some(Space::from_flags(1 << 1, false)),
        Space::from_number(2)
    );
}

#[test]
fn every_number_programs_use_means_something() {
    let known: Vec<u32> = (0..30)
        .filter(|number| Space::from_number(*number).is_some())
        .collect();
    let wanted: Vec<u32> = (0..25).filter(|number| *number != 4).collect();
    assert_eq!(known, wanted);
}

#[test]
fn spaces_a_format_cannot_have_become_ones_it_can() {
    let fitted = Space::from_number(12).unwrap().fitting(true);
    assert_eq!(
        fitted,
        Space {
            signal: Signal::Yuv(Matrix::Bt2020),
            range: Range::Studio,
            transfer: Transfer::Pq,
            primaries: Primaries::Bt2020,
            is_top_left: false,
        }
    );
    assert_eq!(fitted.fitting(false), Space::from_number(12).unwrap());
}

#[test]
fn light_changes_only_where_it_has_to() {
    let new = |from, to| {
        let space = |number| (Space::from_number(number).unwrap(), Depth::Real);
        Conversion::new(space(from), space(to), &Tuning::default(), Light::default())
    };
    assert!(!new(8, 0).changes_light);
    let linear = new(0, 1);
    assert!(linear.changes_light && linear.peak.is_none());
    assert!((linear.light[0][0] - 1.0).abs() < 1e-6);
    let dimmed = new(13, 0);
    assert!((dimmed.peak.unwrap() - 1000.0 / 203.0).abs() < 1e-3);
    let sum: f32 = dimmed.light[1].iter().sum();
    assert!((sum - 10_000.0 / 203.0).abs() < 1e-1);
    assert!(new(13, 1).peak.is_none());
}

#[test]
fn tuning_leaves_grey_grey() {
    let tuning = Tuning {
        brightness: 0.1,
        contrast: 0.5,
        hue: 30.0,
        saturation: 2.0,
    };
    let from = (Space::from_number(8).unwrap(), Depth::Eight);
    let to = (Space::RGB, Depth::Real);
    let conversion = Conversion::new(from, to, &tuning, Light::default());
    let got = conversion.apply([235.0, 128.0, 128.0].map(|code: f32| code / 255.0));
    assert!(
        got.iter().all(|value| (value - 0.6).abs() < 1e-3),
        "{got:?}"
    );
}
