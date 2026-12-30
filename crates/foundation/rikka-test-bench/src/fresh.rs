use std::ffi::OsString;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::timings::{Timings, millis};

const CHILD: &str = "RIKKA_BENCH_SAMPLE";

/// The steps one process timed.
#[derive(Debug, Default)]
pub struct Sample {
    steps: Vec<(String, Duration)>,
}

impl Sample {
    /// Runs `work` once and keeps its time as `step`.
    pub fn time<R>(&mut self, step: impl Into<String>, work: impl FnOnce() -> R) -> R {
        let started = Instant::now();
        let result = std::hint::black_box(work());
        self.steps.push((step.into(), started.elapsed()));
        result
    }

    /// Runs `work` for `rounds` and keeps the median time as `step`.
    ///
    /// # Panics
    ///
    /// When `rounds` is zero.
    pub fn repeat<R>(
        &mut self,
        step: impl Into<String>,
        rounds: usize,
        mut work: impl FnMut() -> R,
    ) {
        let times: Timings = (0..rounds)
            .map(|_| {
                let started = Instant::now();
                std::hint::black_box(work());
                started.elapsed()
            })
            .collect();
        self.steps.push((step.into(), times.median()));
    }
}

/// Starts this program once per sample, so that nothing an earlier sample loaded is warm, and
/// prints the median, fastest and slowest time of each step.
///
/// # Panics
///
/// When a sample cannot start or fails.
pub fn in_fresh_processes(title: &str, samples: usize, work: impl FnOnce(&mut Sample)) {
    if std::env::var_os(CHILD).is_some() {
        let mut sample = Sample::default();
        work(&mut sample);
        for (step, duration) in sample.steps {
            println!("{step}\t{}", duration.as_nanos());
        }
        return;
    }
    let program = std::env::current_exe().expect("the benchmark program's path");
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut steps: Vec<(String, Vec<Duration>)> = Vec::new();
    for _ in 0..samples {
        let output = Command::new(&program)
            .args(&arguments)
            .env(CHILD, "1")
            .stderr(Stdio::inherit())
            .output()
            .expect("a sample process");
        assert!(
            output.status.success(),
            "a sample failed: {}",
            output.status
        );
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let (step, nanos) = line.rsplit_once('\t').expect("a timed step");
            let duration = Duration::from_nanos(nanos.parse().expect("a sample duration"));
            match steps.iter_mut().find(|(known, _)| known == step) {
                Some((_, times)) => times.push(duration),
                None => steps.push((step.to_owned(), vec![duration])),
            }
        }
    }
    println!("\n### {title} ({samples} processes)\n");
    println!("| step | median ms | min ms | max ms |");
    println!("|---|---:|---:|---:|");
    for (step, times) in steps {
        let times: Timings = times.into_iter().collect();
        println!(
            "| {step} | {:.3} | {:.3} | {:.3} |",
            millis(times.median()),
            millis(times.percentile(0.0)),
            millis(times.percentile(1.0))
        );
    }
}
