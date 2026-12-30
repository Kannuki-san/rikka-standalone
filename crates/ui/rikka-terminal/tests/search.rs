use rikka_types::{Key, Modifiers};
use rikka_ui::search::{Action, Step, Tally};

use crate::support::Running;

fn step(running: &mut Running, step: Step) -> Tally {
    running.search.act(Action::Step(step));
    settled_tally(running)
}

fn settled_tally(running: &mut Running) -> Tally {
    running.settle();
    while running.search.is_looking() {
        running.settle();
    }
    running.search.tally()
}

#[test]
fn first_step_is_numbered_by_its_place_in_the_history() {
    let mut running =
        Running::start("echo needle 1; echo needle 2; seq 1 80; echo needle 3; sleep 30");
    running.wait_shown("needle 3");
    running.search.open(Some("needle"));
    settled_tally(&mut running);

    assert_eq!(step(&mut running, Step::Next), Tally::new(3, Some(2)));
    assert_eq!(step(&mut running, Step::Previous), Tally::new(3, Some(1)));
}

#[test]
fn chosen_match_stays_chosen_while_output_scrolls() {
    let mut running = Running::start(
        "printf 'needle 1\\nneedle 2\\nneedle 3\\n'; read go; seq 1 80; echo done; sleep 30",
    );
    running.wait_shown("needle 3");
    running.search.open(Some("needle"));
    settled_tally(&mut running);
    step(&mut running, Step::Next);
    assert_eq!(step(&mut running, Step::Next), Tally::new(3, Some(1)));

    running.chord(Key::Enter, Modifiers::NONE);
    running.wait_shown("done");

    assert_eq!(settled_tally(&mut running), Tally::new(3, Some(1)));
    assert_eq!(step(&mut running, Step::Next), Tally::new(3, Some(2)));
    assert!(
        running.rows().iter().any(|row| row.contains("needle 3")),
        "{:?}",
        running.rows()
    );
}
