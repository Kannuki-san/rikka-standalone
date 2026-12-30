use std::sync::{Mutex, mpsc};
use std::time::Duration;

use files_find::{Completion, Finder, Report};

use crate::support::{Sandbox, named};

fn reports_until_over(finder: &mut Finder, sandbox: &Sandbox, name: &str) -> Vec<Report> {
    let (sender, receiver) = mpsc::channel();
    let sender = Mutex::new(sender);
    let started = finder.start(&sandbox.root(), &named(name), move |report| {
        sender.lock().expect("sender lock").send(report).ok();
    });
    assert!(started);
    std::iter::from_fn(|| receiver.recv_timeout(Duration::from_secs(20)).ok()).collect()
}

fn names(finder: &mut Finder, reports: Vec<Report>) -> (Vec<String>, Vec<Completion>) {
    let batches: Vec<_> = reports
        .into_iter()
        .filter_map(|report| finder.hear(report))
        .collect();
    let mut names: Vec<String> = batches
        .iter()
        .flat_map(|batch| batch.found.iter().map(files_core::Location::name))
        .collect();
    names.sort();
    let completions = batches
        .iter()
        .filter_map(|batch| batch.completion)
        .collect();
    (names, completions)
}

#[test]
fn every_finding_is_delivered_once() {
    let sandbox = Sandbox::new("finder-batches");
    let mut written: Vec<String> = (0..70).map(|index| format!("file{index}.txt")).collect();
    written.iter().for_each(|name| sandbox.file(name, b""));
    written.sort();
    let mut finder = Finder::default();

    let reports = reports_until_over(&mut finder, &sandbox, ".txt");
    let (found, completions) = names(&mut finder, reports);

    assert_eq!(found, written);
    assert_eq!(completions, [Completion::Exhausted]);
    assert_eq!(finder.count(), 70);
    assert!(finder.is_active() && !finder.is_running());
}

#[test]
fn replaced_search_reports_nothing_more() {
    let sandbox = Sandbox::new("finder-replaced");
    sandbox.file("old.txt", b"");
    sandbox.file("new.md", b"");
    let mut finder = Finder::default();

    let late = reports_until_over(&mut finder, &sandbox, ".txt");
    let replaced = finder.round();
    let current = reports_until_over(&mut finder, &sandbox, ".md");

    assert_eq!(names(&mut finder, late), (Vec::new(), Vec::new()));
    assert!(finder.is_running());
    assert!(!finder.is_current(replaced));
    let (found, completions) = names(&mut finder, current);
    assert_eq!(found, ["new.md"]);
    assert_eq!(completions, [Completion::Exhausted]);
}

#[test]
fn stopped_search_reports_nothing_more() {
    let sandbox = Sandbox::new("finder-stopped");
    sandbox.file("old.txt", b"");
    let mut finder = Finder::default();

    let late = reports_until_over(&mut finder, &sandbox, ".txt");
    let round = finder.round();
    finder.stop();

    assert_eq!(names(&mut finder, late), (Vec::new(), Vec::new()));
    assert!(!finder.is_current(round) && !finder.is_active());
    assert_eq!(finder.count(), 0);
}
