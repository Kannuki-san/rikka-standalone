use std::fmt;

use bench_report::{Case, Measured, Unit};
use ui_scene::Scenario;

use super::Plan;
use super::framework::Framework;
use super::measurement::{Hover, Idle, Measurement, Startup, Steady};
use super::process::Memory;
use super::stats::{median, spread};

const MIB: f64 = 1_048_576.0;

const NANOSECONDS: f64 = 1e6;

#[derive(Clone, Debug)]
pub struct Record {
    pub framework: Framework,
    pub scenario: Scenario,
    pub repetition: usize,
    pub measurement: Measurement,
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub framework: Framework,
    pub scenario: Scenario,
    pub repetition: usize,
    pub error: String,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub records: Vec<Record>,
    pub failures: Vec<Failure>,
}

#[derive(Debug)]
pub struct Markdown<'a> {
    report: &'a Report,
    plan: &'a Plan,
}

struct Metric {
    folder: &'static str,
    unit: Unit,
    read: fn(&Measurement) -> Option<f64>,
}

const METRICS: [Metric; 5] = [
    Metric {
        folder: "start",
        unit: Unit::Nanoseconds,
        read: |measurement| match measurement {
            Measurement::Startup(startup) => Some(startup.first_frame_ms * NANOSECONDS),
            _ => None,
        },
    },
    Metric {
        folder: "frame",
        unit: Unit::Nanoseconds,
        read: |measurement| match measurement {
            Measurement::Steady(steady) => Some(steady.cpu_ms_per_frame * NANOSECONDS),
            Measurement::Hover(hover) => Some(hover.cpu_ms_per_move * NANOSECONDS),
            _ => None,
        },
    },
    Metric {
        folder: "rate",
        unit: Unit::FramesPerSecond,
        read: |measurement| match measurement {
            Measurement::Steady(steady) => Some(steady.fps),
            _ => None,
        },
    },
    Metric {
        folder: "memory",
        unit: Unit::Bytes,
        read: |measurement| match measurement {
            Measurement::Startup(startup) => Some(startup.memory.pss as f64),
            Measurement::Idle(idle) => Some(idle.memory.pss as f64),
            _ => None,
        },
    },
    Metric {
        folder: "gpu-memory",
        unit: Unit::Bytes,
        read: |measurement| match measurement {
            Measurement::Startup(startup) => startup.gpu_memory.map(|bytes| bytes as f64),
            Measurement::Idle(idle) => idle.gpu_memory.map(|bytes| bytes as f64),
            _ => None,
        },
    },
];

struct Row<'a> {
    framework: Framework,
    runs: Vec<&'a Measurement>,
}

impl Report {
    #[must_use]
    pub fn markdown<'a>(&'a self, plan: &'a Plan) -> Markdown<'a> {
        Markdown { report: self, plan }
    }

    #[must_use]
    pub fn cases(&self, plan: &Plan) -> Vec<Case> {
        let mut cases = Vec::new();
        for metric in &METRICS {
            for scenario in &plan.scenarios {
                let measured: Vec<Measured> = plan
                    .frameworks
                    .iter()
                    .filter_map(|framework| self.measured(metric, *framework, *scenario))
                    .collect();
                if !measured.is_empty() {
                    cases.push(Case {
                        id: format!("{}/{scenario}", metric.folder),
                        unit: metric.unit,
                        measured,
                    });
                }
            }
        }
        cases
    }

    fn measured(
        &self,
        metric: &Metric,
        framework: Framework,
        scenario: Scenario,
    ) -> Option<Measured> {
        let values: Vec<f64> = self
            .of(framework, scenario)
            .filter_map(metric.read)
            .collect();
        if values.is_empty() {
            return None;
        }
        let (low, high) = spread(values.iter().copied());
        Some(Measured {
            engine: framework.name().to_owned(),
            value: median(values),
            low,
            high,
        })
    }

    fn of(&self, framework: Framework, scenario: Scenario) -> impl Iterator<Item = &Measurement> {
        self.records
            .iter()
            .filter(move |record| record.framework == framework && record.scenario == scenario)
            .map(|record| &record.measurement)
    }
}

impl fmt::Display for Markdown<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        for scenario in &self.plan.scenarios {
            let rows: Vec<Row<'_>> = self
                .plan
                .frameworks
                .iter()
                .map(|framework| Row {
                    framework: *framework,
                    runs: self.report.of(*framework, *scenario).collect(),
                })
                .filter(|row| !row.runs.is_empty())
                .collect();
            let Some(first) = rows.first() else {
                continue;
            };
            writeln!(out, "\n### {scenario}\n")?;
            match first.runs[0] {
                Measurement::Startup(_) => startup_table(out, &rows)?,
                Measurement::Steady(_) => steady_table(out, &rows)?,
                Measurement::Idle(_) => idle_table(out, &rows)?,
                Measurement::Hover(_) => hover_table(out, &rows)?,
            }
        }
        if !self.report.failures.is_empty() {
            writeln!(out, "\n### Failures\n")?;
            for failure in &self.report.failures {
                writeln!(
                    out,
                    "- {} {} (run {}): {}",
                    failure.framework, failure.scenario, failure.repetition, failure.error
                )?;
            }
        }
        Ok(())
    }
}

impl<'a> Row<'a> {
    fn measured<T>(&self, pick: fn(&'a Measurement) -> Option<&'a T>) -> Vec<&'a T> {
        self.runs.iter().filter_map(|run| pick(run)).collect()
    }

    fn memory_mb(&self, read: fn(Memory) -> u64) -> String {
        format!(
            "{:.1}",
            median(self.runs.iter().map(|run| read(run.memory()) as f64)) / MIB
        )
    }
}

fn startup_table(out: &mut fmt::Formatter<'_>, rows: &[Row<'_>]) -> fmt::Result {
    writeln!(
        out,
        "| Framework | First frame ms | Range | Window | RSS MB | PSS MB | Private MB | GPU MB |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"
    )?;
    for row in rows {
        let runs: Vec<&Startup> = row.measured(|run| match run {
            Measurement::Startup(startup) => Some(startup),
            _ => None,
        });
        let first = runs.iter().map(|run| run.first_frame_ms);
        let (low, high) = spread(first.clone());
        let (width, height) = runs[0].window;
        writeln!(
            out,
            "| {} | {:.0} | {low:.0}–{high:.0} | {width}×{height} | {} | {} | {} | {} |",
            row.framework,
            median(first),
            row.memory_mb(|memory| memory.rss),
            row.memory_mb(|memory| memory.pss),
            row.memory_mb(|memory| memory.private),
            gpu_mb(runs.iter().map(|run| run.gpu_memory)),
        )?;
    }
    Ok(())
}

fn steady_table(out: &mut fmt::Formatter<'_>, rows: &[Row<'_>]) -> fmt::Result {
    writeln!(
        out,
        "| Framework | FPS | CPU ms/frame | Range | Main thread ms/frame | CPU % | Frame p50 / p99 ms | Jank % | GPU MB | RSS MB | Server ms/frame |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"
    )?;
    for row in rows {
        let runs: Vec<&Steady> = row.measured(|run| match run {
            Measurement::Steady(steady) => Some(steady),
            _ => None,
        });
        let field = |read: fn(&Steady) -> f64| median(runs.iter().map(|run| read(run)));
        let (low, high) = spread(runs.iter().map(|run| run.cpu_ms_per_frame));
        writeln!(
            out,
            "| {} | {:.1} | {:.2} | {low:.2}–{high:.2} | {:.2} | {:.1} | {:.1} / {:.1} | {:.1} | {} | {} | {:.2} |",
            row.framework,
            field(|run| run.fps),
            field(|run| run.cpu_ms_per_frame),
            field(|run| run.main_thread_ms_per_frame),
            field(|run| run.cpu_percent),
            field(|run| run.frames.p50_ms),
            field(|run| run.frames.p99_ms),
            field(|run| run.frames.jank_percent),
            gpu_mb(runs.iter().map(|run| run.gpu_memory)),
            row.memory_mb(|memory| memory.rss),
            field(|run| run.server_ms_per_frame),
        )?;
    }
    Ok(())
}

fn idle_table(out: &mut fmt::Formatter<'_>, rows: &[Row<'_>]) -> fmt::Result {
    writeln!(
        out,
        "| Framework | CPU % | Wakeups/s | RSS MB | PSS MB | GPU MB | Server % |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |"
    )?;
    for row in rows {
        let runs: Vec<&Idle> = row.measured(|run| match run {
            Measurement::Idle(idle) => Some(idle),
            _ => None,
        });
        let field = |read: fn(&Idle) -> f64| median(runs.iter().map(|run| read(run)));
        writeln!(
            out,
            "| {} | {:.2} | {:.1} | {} | {} | {} | {:.2} |",
            row.framework,
            field(|run| run.cpu_percent),
            field(|run| run.wakeups_per_second),
            row.memory_mb(|memory| memory.rss),
            row.memory_mb(|memory| memory.pss),
            gpu_mb(runs.iter().map(|run| run.gpu_memory)),
            field(|run| run.server_percent),
        )?;
    }
    Ok(())
}

fn hover_table(out: &mut fmt::Formatter<'_>, rows: &[Row<'_>]) -> fmt::Result {
    writeln!(
        out,
        "| Framework | CPU % | CPU ms/move | Range | Main thread ms/move | RSS MB | Server % |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |"
    )?;
    for row in rows {
        let runs: Vec<&Hover> = row.measured(|run| match run {
            Measurement::Hover(hover) => Some(hover),
            _ => None,
        });
        let field = |read: fn(&Hover) -> f64| median(runs.iter().map(|run| read(run)));
        let (low, high) = spread(runs.iter().map(|run| run.cpu_ms_per_move));
        writeln!(
            out,
            "| {} | {:.1} | {:.2} | {low:.2}–{high:.2} | {:.2} | {} | {:.1} |",
            row.framework,
            field(|run| run.cpu_percent),
            field(|run| run.cpu_ms_per_move),
            field(|run| run.main_thread_ms_per_move),
            row.memory_mb(|memory| memory.rss),
            field(|run| run.server_percent),
        )?;
    }
    Ok(())
}

fn gpu_mb(values: impl Iterator<Item = Option<u64>>) -> String {
    let known: Vec<f64> = values.flatten().map(|bytes| bytes as f64 / MIB).collect();
    match known.is_empty() {
        true => "–".to_owned(),
        false => format!("{:.0}", median(known)),
    }
}
