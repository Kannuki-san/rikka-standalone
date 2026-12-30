use crate::results::Unit;

const TIMES: [(f64, &str); 4] = [(1e9, "s"), (1e6, "ms"), (1e3, "µs"), (1.0, "ns")];
const SIZES: [(f64, &str); 4] = [(1e9, "GB"), (1e6, "MB"), (1e3, "kB"), (1.0, "B")];

pub(crate) fn shown(unit: Unit, value: f64) -> String {
    match unit {
        Unit::Nanoseconds => scaled(value, &TIMES),
        Unit::Bytes => scaled(value, &SIZES),
        Unit::FramesPerSecond => format!("{} fps", three_digits(value)),
    }
}

pub(crate) fn ratio(value: f64, to: f64) -> String {
    format!("{}×", three_digits(value / to))
}

fn scaled(value: f64, scales: &[(f64, &str)]) -> String {
    let (scale, unit) = scales
        .iter()
        .find(|(scale, _)| value >= *scale)
        .or(scales.last())
        .expect("every unit has scales");
    format!("{} {unit}", three_digits(value / scale))
}

fn three_digits(value: f64) -> String {
    match value {
        value if value >= 99.95 => format!("{value:.0}"),
        value if value >= 9.995 => format!("{value:.1}"),
        value => format!("{value:.2}"),
    }
}
