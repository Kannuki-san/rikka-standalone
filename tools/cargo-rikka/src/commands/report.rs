use std::fmt::Write as _;
use std::time::{Duration, Instant};

use crate::engine::Built;
use crate::executor::{Executor, Origin};
use crate::store::Swept;

const SLOWEST: usize = 15;

pub(crate) fn summarize(built: &Built, executor: &Executor, begun: Instant, timings: bool) {
    if timings {
        show_slowest(built);
    }
    let failed: Vec<String> = built
        .tests
        .iter()
        .flat_map(|tested| {
            tested
                .outcomes
                .iter()
                .filter(|outcome| !outcome.passed())
                .map(|outcome| format!("{} {}", tested.label, outcome.name))
        })
        .collect();
    for name in &failed {
        eprintln!("failed: {name}");
    }
    let count = |wanted: fn(&Origin) -> bool| {
        built
            .steps
            .iter()
            .filter(|step| wanted(&step.origin))
            .count()
    };
    let mut line = match built.failures {
        0 => "finished".to_owned(),
        1 => "1 target failed".to_owned(),
        failures => format!("{failures} targets failed"),
    };
    let _ = write!(line, " in {:.1} s", begun.elapsed().as_secs_f64());
    if !built.tests.is_empty() {
        let total: usize = built.tests.iter().map(|tested| tested.outcomes.len()).sum();
        let _ = write!(
            line,
            ": {} tests passed, {} failed",
            total - failed.len(),
            failed.len()
        );
    }
    let _ = write!(
        line,
        "; {} steps run, {} from the cache, {} unchanged",
        count(|origin| matches!(origin, Origin::Executed(_))),
        count(|origin| *origin == Origin::Cached),
        count(|origin| *origin == Origin::Remembered),
    );
    if let Some((sent, received)) = executor.traffic() {
        let _ = write!(
            line,
            "; sent {:.1} MB, received {:.1} MB",
            megabytes(sent),
            megabytes(received)
        );
    }
    eprintln!("{line}");
}

fn show_slowest(built: &Built) {
    let mut slowest: Vec<_> = built.steps.iter().collect();
    slowest.sort_by_key(|step| {
        let worked = match step.origin {
            Origin::Executed(took) => took,
            Origin::Cached | Origin::Remembered => Duration::ZERO,
        };
        std::cmp::Reverse((worked, step.ended - step.started))
    });
    for step in slowest.into_iter().take(SLOWEST) {
        let worked = match step.origin {
            Origin::Executed(took) => format!("{:.2} s of work", took.as_secs_f64()),
            Origin::Cached => "from the cache".to_owned(),
            Origin::Remembered => "unchanged".to_owned(),
        };
        eprintln!(
            "{:7.2} s from {:7.2} s  {} ({worked})",
            (step.ended - step.started).as_secs_f64(),
            step.started.as_secs_f64(),
            step.label
        );
    }
}

pub(crate) fn swept(swept: &Swept) {
    if swept.files > 0 {
        eprintln!(
            "removed {} unused files ({:.1} MB) from the cache",
            swept.files,
            megabytes(swept.bytes)
        );
    }
}

fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / 1e6
}
