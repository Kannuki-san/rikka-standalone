use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use criterion::measurement::WallTime;
use criterion::{BenchmarkGroup, Criterion, SamplingMode};
use serde::Deserialize;

use crate::engines::Engine;
use crate::error::{Error, Result};
use crate::format::shown;
use crate::machine::{self, Machine};
use crate::render::render;
use crate::results::{Case, Measured, Results, Unit};
use crate::workspace::Workspace;

const RECORD: &str = "--record";
const CARGO_SWITCH: &str = "--bench";
const WARM_UP: Duration = Duration::from_secs(1);
const MEASURING: Duration = Duration::from_secs(3);
const SAMPLES: usize = 60;
const SHORTEST: Duration = Duration::from_millis(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Repeated,
    OncePerSample { samples: usize },
}

#[derive(Debug)]
pub struct Suite {
    name: &'static str,
    workspace: Workspace,
    records: bool,
    words: Vec<String>,
    cases: Vec<Case>,
}

#[expect(
    missing_debug_implementations,
    reason = "Criterion's groups implement no Debug"
)]
pub struct Comparison<'a> {
    group: BenchmarkGroup<'a, WallTime>,
    folder: PathBuf,
    measured: Vec<Measured>,
}

#[derive(Deserialize)]
struct Estimates {
    median: Estimate,
}

#[derive(Deserialize)]
struct Estimate {
    point_estimate: f64,
    confidence_interval: Interval,
}

#[derive(Deserialize)]
struct Interval {
    lower_bound: f64,
    upper_bound: f64,
}

impl Suite {
    pub fn run(name: &'static str, measure: impl FnOnce(&mut Suite) -> Result<()>) -> ExitCode {
        match Self::open(name).and_then(|mut suite| {
            measure(&mut suite)?;
            suite.finish()
        }) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: {error}");
                ExitCode::FAILURE
            }
        }
    }

    fn open(name: &'static str) -> Result<Self> {
        let arguments: Vec<String> = std::env::args()
            .skip(1)
            .filter(|argument| argument != CARGO_SWITCH)
            .collect();
        let records = arguments.iter().any(|argument| argument == RECORD);
        let words: Vec<String> = arguments
            .into_iter()
            .filter(|argument| argument != RECORD)
            .collect();
        if records && !words.is_empty() {
            return Err(Error::PartialRecord);
        }
        Ok(Self {
            name,
            workspace: Workspace::find()?,
            records,
            words,
            cases: Vec::new(),
        })
    }

    #[must_use]
    pub fn words(&self) -> &[String] {
        &self.words
    }

    fn picks(&self, case: &str) -> bool {
        self.words.is_empty() || self.words.iter().any(|word| case.contains(word.as_str()))
    }

    pub fn physical_cores(&self) -> Result<usize> {
        machine::physical_cores()
    }

    pub fn compare(
        &mut self,
        case: &str,
        mode: Mode,
        run: impl FnOnce(&mut Comparison<'_>) -> Result<()>,
    ) -> Result<()> {
        if !self.picks(case) {
            return Ok(());
        }
        let output = self.workspace.folder().join("target/criterion");
        let mut criterion = Criterion::default()
            .without_plots()
            .output_directory(&output);
        let group_name = format!("{}-{}", self.name, case.replace('/', "-"));
        let folder = output.join(&group_name);
        let mut group = criterion.benchmark_group(group_name);
        match mode {
            Mode::Repeated => group
                .sample_size(SAMPLES)
                .warm_up_time(WARM_UP)
                .measurement_time(MEASURING),
            Mode::OncePerSample { samples } => group
                .sampling_mode(SamplingMode::Flat)
                .sample_size(samples)
                .warm_up_time(SHORTEST)
                .measurement_time(SHORTEST),
        };
        let mut comparison = Comparison {
            group,
            folder,
            measured: Vec::new(),
        };
        run(&mut comparison)?;
        let measured = comparison.measured;
        self.add(Case {
            id: case.to_owned(),
            unit: Unit::Nanoseconds,
            measured,
        });
        Ok(())
    }

    pub fn add(&mut self, case: Case) {
        self.cases.push(case);
    }

    fn finish(self) -> Result<()> {
        println!("\n{}", table(&self.cases)?);
        if !self.records {
            return Ok(());
        }
        let mut versions = BTreeMap::new();
        for one in self.cases.iter().flat_map(|case| &case.measured) {
            if !versions.contains_key(&one.engine) {
                let version = Engine::named(&one.engine)?.version(&self.workspace)?;
                versions.insert(one.engine.clone(), version);
            }
        }
        let results = Results {
            suite: self.name.to_owned(),
            recorded: jiff::ZonedDateTime::now().date().to_string(),
            machine: Machine::here()?,
            versions,
            cases: self.cases,
        };
        let folder = self.workspace.folder();
        results.write(&folder.join(format!("results/{}.json", self.name)))?;
        render(folder)?.write(folder)
    }
}

impl Comparison<'_> {
    pub fn engine(
        &mut self,
        engine: &str,
        run: impl FnMut(&mut criterion::Bencher<'_>),
    ) -> Result<()> {
        self.engine_over(engine, 1, run)
    }

    pub fn engine_over(
        &mut self,
        engine: &str,
        steps: u32,
        run: impl FnMut(&mut criterion::Bencher<'_>),
    ) -> Result<()> {
        self.group.bench_function(engine, run);
        let path = self.folder.join(engine).join("new/estimates.json");
        let bytes = std::fs::read(&path).map_err(Error::file(&path))?;
        let Estimates { median } =
            serde_json::from_slice(&bytes).map_err(|source| Error::Json { path, source })?;
        let per_step = |nanoseconds: f64| nanoseconds / f64::from(steps);
        self.measured.push(Measured {
            engine: engine.to_owned(),
            value: per_step(median.point_estimate),
            low: per_step(median.confidence_interval.lower_bound),
            high: per_step(median.confidence_interval.upper_bound),
        });
        Ok(())
    }
}

fn table(cases: &[Case]) -> Result<String> {
    let mut lines = vec![
        "| case | engine | median | low | high |".to_owned(),
        "|---|---|---:|---:|---:|".to_owned(),
    ];
    for case in cases {
        for one in &case.measured {
            lines.push(format!(
                "| {} | {} | {} | {} | {} |",
                case.id,
                Engine::named(&one.engine)?.name,
                shown(case.unit, one.value),
                shown(case.unit, one.low),
                shown(case.unit, one.high),
            ));
        }
    }
    Ok(lines.join("\n"))
}
