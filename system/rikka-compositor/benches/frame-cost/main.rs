mod measure;

use std::time::Duration;

use measure::{APP, Plan, Scenario, header, measure};
use rikka_compositor::Extent;
use rikka_test_bench::Arguments;

const PLAN: Plan = Plan {
    extent: Extent {
        width: 2560,
        height: 1440,
    },
    millihertz: 180_000,
    frames: 240,
    cycles: 5,
    rest: Duration::from_secs(3),
    settle: Duration::from_millis(900),
    glass: true,
    warm: false,
};

fn main() {
    let arguments = Arguments::read();
    let app = std::env::var_os(APP).is_some();
    let scenarios: Vec<Scenario> = Scenario::ALL
        .into_iter()
        .filter(|scenario| app || !scenario.needs_app())
        .filter(|scenario| arguments.picks(scenario.name()))
        .collect();
    let plan = Plan {
        glass: !arguments.has("solid"),
        warm: arguments.has("warm"),
        ..PLAN
    };
    let measured = measure(plan, &scenarios);
    println!("{}", header());
    for one in &measured {
        println!("{one}");
        assert!(
            one.name == Scenario::Idle.name() || one.painted() > 0,
            "{} drew nothing",
            one.name
        );
    }
    for one in &measured {
        for timeline in &one.timelines {
            print!("\n{timeline}");
        }
    }
}
