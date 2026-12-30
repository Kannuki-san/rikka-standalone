mod error;
mod framework;
mod gpu;
mod measurement;
mod process;
mod report;
mod runner;
mod session;
mod stats;
mod supervised;

use ui_scene::Scenario;

pub use error::Error;
pub use framework::Framework;
pub use measurement::{Hover, Idle, Measurement, Startup, Steady};
pub use process::Memory;
pub use report::{Failure, Markdown, Record, Report};
pub use runner::Timing;
pub use stats::FrameTimes;

use runner::Runner;
use session::Session;

const STARTUP_LAUNCHES: usize = 5;

#[derive(Clone, Debug)]
pub struct Plan {
    pub frameworks: Vec<Framework>,
    pub scenarios: Vec<Scenario>,
    pub repetitions: usize,
    pub timing: Timing,
}

pub fn run(plan: &Plan, progress: impl Fn(&str)) -> Result<Report, Error> {
    let session = Session::start()?;
    let mut runner = Runner::new(&session, plan.timing)?;
    let mut report = Report::default();
    for repetition in 0..plan.repetitions {
        for scenario in &plan.scenarios {
            let launches = match scenario {
                Scenario::Startup => STARTUP_LAUNCHES,
                _ => 1,
            };
            for turn in 0..plan.frameworks.len() {
                let framework = plan.frameworks[(turn + repetition) % plan.frameworks.len()];
                for _ in 0..launches {
                    progress(&format!(
                        "measuring {framework} {scenario} (run {})",
                        repetition + 1
                    ));
                    match runner.measure(framework, *scenario) {
                        Ok(measurement) => report.records.push(Record {
                            framework,
                            scenario: *scenario,
                            repetition,
                            measurement,
                        }),
                        Err(error) => {
                            progress(&format!("{framework} {scenario} failed: {error}"));
                            report.failures.push(Failure {
                                framework,
                                scenario: *scenario,
                                repetition,
                                error: error.to_string(),
                            });
                        }
                    }
                }
            }
        }
    }
    Ok(report)
}
