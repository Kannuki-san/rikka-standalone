use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use bench_report::{render, suites};

const WORKSPACE: &str = "..";

fn files(folder: &str, extension: &str) -> BTreeSet<PathBuf> {
    let path = Path::new(WORKSPACE).join(folder);
    std::fs::read_dir(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .map(|entry| Path::new(folder).join(entry.expect("a folder entry").file_name()))
        .filter(|path| path.extension().is_some_and(|found| found == extension))
        .collect()
}

#[test]
fn the_page_and_its_charts_show_the_recorded_results() {
    let rendered = render(Path::new(WORKSPACE)).expect("the results render");
    for (path, contents) in rendered.files() {
        let committed = std::fs::read_to_string(Path::new(WORKSPACE).join(path)).ok();
        assert!(
            committed.as_ref() == Some(contents),
            "{} is stale; run `cargo rikka run render-results` in benchmarks/",
            path.display()
        );
    }
    let charts: BTreeSet<PathBuf> = rendered
        .files()
        .keys()
        .filter(|path| path.starts_with("charts"))
        .cloned()
        .collect();
    assert_eq!(files("charts", "svg"), charts);
}

#[test]
fn every_result_belongs_to_a_page() {
    let shown: BTreeSet<PathBuf> = suites()
        .map(|suite| PathBuf::from(format!("results/{suite}.json")))
        .collect();
    let unknown: Vec<PathBuf> = files("results", "json")
        .difference(&shown)
        .cloned()
        .collect();
    assert!(unknown.is_empty(), "no page shows {unknown:?}");
}
