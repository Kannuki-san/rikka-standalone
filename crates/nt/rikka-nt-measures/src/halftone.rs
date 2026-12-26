//! Palettes of 256 colours pictures are dithered with.

fn level(step: u32, steps: u32, gamma: u16) -> u8 {
    const UNIT: f32 = 10_000.0;
    let light = step as f32 / (steps - 1) as f32;
    (light.powf(UNIT / f32::from(gamma.max(1))) * 255.0).round() as u8
}

/// Every mix of even steps of red, green and blue, red changing first.
#[must_use]
pub fn cube(steps: [u32; 3], gammas: [u16; 3]) -> Vec<[u8; 3]> {
    let [reds, greens, blues] = steps;
    let channel = |step, index: usize| level(step, steps[index], gammas[index]);
    (0..reds * greens * blues)
        .map(|index| {
            [
                channel(index % reds, 0),
                channel(index / reds % greens, 1),
                channel(index / (reds * greens), 2),
            ]
        })
        .collect()
}
