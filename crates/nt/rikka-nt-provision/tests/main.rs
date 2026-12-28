use std::time::Duration;

use rikka_nt_provision::service::Report;
use rikka_nt_provision::{Failure, Phase, Progress, Step};

#[test]
fn steps_travel_unchanged() {
    let running = |phase, remaining| {
        Step::Running(Progress {
            phase,
            done: 5,
            total: 10,
            remaining,
        })
    };
    for step in [
        running(Phase::Preparing, None),
        running(Phase::Copying, Some(Duration::from_secs(90))),
        running(Phase::Finishing, Some(Duration::ZERO)),
        Step::Done,
        Step::Failed(Failure::Download),
        Step::Failed(Failure::Changed),
        Step::Failed(Failure::Space { needed: 7, free: 3 }),
        Step::Failed(Failure::Busy),
        Step::Failed(Failure::Cancelled),
        Step::Failed(Failure::Refused),
        Step::Failed(Failure::Other("a reason".to_owned())),
    ] {
        assert_eq!(Step::from(Report::from(&step)), step);
    }
}
