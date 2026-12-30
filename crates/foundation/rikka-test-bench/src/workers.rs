use std::time::Instant;

use crate::arguments::Arguments;
use crate::timings::{Timings, micros};

/// Work that is done in steps by a number of workers.
#[derive(Clone, Copy, Debug)]
pub struct Stepped {
    /// What the table and the arguments call it.
    pub name: &'static str,
    /// The timed steps of one sample.
    pub steps: u32,
    /// Prepares the work for a number of workers and gives what does one step.
    pub prepare: fn(usize) -> Box<dyn FnMut()>,
}

/// Prints the time of one step of every picked case for 1, 2, 4, … workers up to one per
/// processor, over `samples` that are each prepared anew and leave their first step untimed.
///
/// # Panics
///
/// When `samples` is zero.
pub fn step_with_workers(cases: &[Stepped], samples: usize) {
    let arguments = Arguments::read();
    println!("| case | workers | median µs/step | min µs/step | max µs/step |");
    println!("|---|---:|---:|---:|---:|");
    for case in cases {
        if !arguments.picks(case.name) {
            continue;
        }
        for workers in worker_counts() {
            let times: Timings = (0..samples)
                .map(|_| {
                    let mut step = (case.prepare)(workers);
                    step();
                    let started = Instant::now();
                    for _ in 0..case.steps {
                        step();
                    }
                    started.elapsed() / case.steps
                })
                .collect();
            println!(
                "| {} | {workers} | {:.2} | {:.2} | {:.2} |",
                case.name,
                micros(times.median()),
                micros(times.percentile(0.0)),
                micros(times.percentile(1.0)),
            );
        }
    }
}

fn worker_counts() -> Vec<usize> {
    let most = std::thread::available_parallelism().map_or(1, usize::from);
    let mut counts: Vec<usize> = std::iter::successors(Some(1), |count| Some(count * 2))
        .take_while(|&count| count < most)
        .collect();
    counts.push(most);
    counts
}
