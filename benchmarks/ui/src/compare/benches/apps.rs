use std::process::ExitCode;
use std::time::Duration;

use bench_report::{Error, Suite};
use ui_compare::{Framework, Plan, Timing};
use ui_scene::Scenario;

const REPETITIONS: usize = 3;

const TIMING: Timing = Timing {
    warm_up: Duration::from_secs(3),
    window: Duration::from_secs(10),
};

fn main() -> ExitCode {
    Suite::run("ui-apps", |suite| {
        let failed = |error: String| Error::Measuring(error);
        let mut frameworks = Vec::new();
        let mut scenarios = Vec::new();
        for word in suite.words() {
            match Framework::from_name(word) {
                Some(framework) => frameworks.push(framework),
                None => scenarios.push(
                    word.parse::<Scenario>()
                        .map_err(|error| failed(error.to_string()))?,
                ),
            }
        }
        if frameworks.is_empty() {
            frameworks = Framework::ALL.to_vec();
        }
        if scenarios.is_empty() {
            scenarios = Scenario::ALL.to_vec();
        }
        let plan = Plan {
            frameworks,
            scenarios,
            repetitions: REPETITIONS,
            timing: TIMING,
        };
        let report = ui_compare::run(&plan, |step| eprintln!("{step}"))
            .map_err(|error| failed(error.to_string()))?;
        println!("{}", report.markdown(&plan));
        if !report.failures.is_empty() {
            return Err(failed(format!("{} runs failed", report.failures.len())));
        }
        for case in report.cases(&plan) {
            suite.add(case);
        }
        Ok(())
    })
}
