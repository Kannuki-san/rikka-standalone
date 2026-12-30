use std::fmt::Write;

use crate::chart::Scheme;
use crate::engines::{Engine, RIKKA};
use crate::error::Result;
use crate::format::{ratio, shown};
use crate::pages::Chart;
use crate::render::{Recorded, chart_path};
use crate::results::Results;

const INTRODUCTION: &str = "\
<!-- Written by `cargo rikka bench -- --record`; edit benchmarks/report instead. -->

# Benchmarks

Rikka's libraries measured against the ones other projects use for the same work. Every case that \
is measured is shown, also where Rikka is slower.
";

const UNRECORDED: &str = "No results are recorded yet.\n";

const READING: &str = "\
## How to read the charts

- Bars show the median, and shorter is better unless a chart says otherwise.
- The bars of one group share a scale, on which the largest value fills the width. Different \
groups have different scales.
- The thin line on a bar is the 95 % confidence interval of the median, left out where it is too \
narrow to see.
";

const RUNNING: &str = "\
## Run them yourself

You need Linux and [Nix](https://nixos.org). Everything else, the other engines included, is \
fetched and built at pinned versions.

```sh
nix develop
cd benchmarks
cargo rikka bench -p layout_bench          # one package
cargo rikka bench -p layout_bench -- list  # only the cases whose name contains a word
cargo rikka bench -- --record              # everything, then rewrite this page and its charts
cargo rikka test                           # check that the engines do the same work
```

Close other programs first, and compare only numbers from the same machine. The suites are in the \
folders beside this page, and the numbers behind the charts in [results](results).
";

pub(crate) fn readme(recorded: &[Recorded]) -> Result<String> {
    let mut page = String::from(INTRODUCTION);
    page.push('\n');
    if recorded.is_empty() {
        page.push_str(UNRECORDED);
    } else {
        page.push_str(&summary(recorded)?);
        page.push('\n');
        page.push_str(READING);
    }
    for one in recorded {
        page.push('\n');
        page.push_str(&section(one)?);
    }
    page.push('\n');
    page.push_str(RUNNING);
    Ok(page)
}

fn summary(recorded: &[Recorded]) -> Result<String> {
    let mut lines = vec![
        "| | Compared with | Rikka is best in |".to_owned(),
        "|---|---|---:|".to_owned(),
    ];
    for one in recorded {
        let best = one
            .results
            .cases
            .iter()
            .filter(|case| case.best().is_some_and(|best| best.engine == RIKKA))
            .count();
        let others = engines(&one.results)?
            .into_iter()
            .filter(|engine| engine.key != RIKKA)
            .map(|engine| engine.name)
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "| [{}](#{}) | {others} | {best} of {} |",
            one.page.title,
            anchor(one.page.title),
            one.results.cases.len()
        ));
    }
    Ok(lines.join("\n") + "\n")
}

fn section(one: &Recorded) -> Result<String> {
    let mut text = format!("## {}\n\n{}\n", one.page.title, one.page.about);
    for figure in one.page.charts {
        let [light, dark] = Scheme::ALL.map(|scheme| chart_path(&one.page, figure, scheme));
        write!(
            text,
            "\n### {title}\n\n{about}\n\n\
             <picture>\n  \
             <source media=\"(prefers-color-scheme: dark)\" srcset=\"{dark}\">\n  \
             <img src=\"{light}\" alt=\"{page}: {title}. The numbers are in the table below.\">\n\
             </picture>\n\n\
             <details>\n<summary>Numbers</summary>\n\n{table}\n</details>\n",
            title = figure.title,
            about = figure.about,
            page = one.page.title,
            table = table(one, figure)?,
        )
        .expect("a string takes any text");
    }
    write!(text, "\n{}", conditions(&one.results)?).expect("a string takes any text");
    Ok(text)
}

fn table(one: &Recorded, figure: &Chart) -> Result<String> {
    let mut lines = vec![
        "| | Engine | Median | Low | High | Against the best |".to_owned(),
        "|---|---|---:|---:|---:|---:|".to_owned(),
    ];
    for (label, case) in one.groups(figure) {
        let mut label = label;
        for measured in &case.measured {
            let name = Engine::named(&measured.engine)?.name;
            lines.push(format!(
                "| {label} | {} | {} | {} | {} | {} |",
                match measured.engine == RIKKA {
                    true => format!("**{name}**"),
                    false => name.to_owned(),
                },
                shown(case.unit, measured.value),
                shown(case.unit, measured.low),
                shown(case.unit, measured.high),
                case.best()
                    .map(|best| ratio(measured.value, best.value))
                    .unwrap_or_default(),
            ));
            label = "";
        }
    }
    Ok(lines.join("\n") + "\n")
}

fn conditions(results: &Results) -> Result<String> {
    let machine = &results.machine;
    let versions = engines(results)?
        .into_iter()
        .map(|engine| {
            let version = &results.versions[engine.key];
            match engine.home {
                Some(home) => format!("[{}]({home}) {version}", engine.name),
                None => format!("{} on {version}", engine.name),
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut parts = vec![
        format!(
            "{} ({} cores, {} threads)",
            machine.processor, machine.cores, machine.threads
        ),
        format!("{} GiB of memory", machine.memory_gib),
    ];
    parts.extend(machine.graphics.iter().cloned());
    parts.push(machine.kernel.clone());
    parts.extend(
        machine
            .governor
            .as_ref()
            .map(|governor| format!("`{governor}` CPU governor")),
    );
    Ok(format!(
        "<sub>Measured on {} with {versions}.<br>{}.</sub>\n",
        results.recorded,
        parts.join(", ")
    ))
}

fn engines(results: &Results) -> Result<Vec<&'static Engine>> {
    let mut found: Vec<&'static Engine> = Vec::new();
    for one in results.cases.iter().flat_map(|case| &case.measured) {
        let engine = Engine::named(&one.engine)?;
        if !found.iter().any(|known| known.key == engine.key) {
            found.push(engine);
        }
    }
    Ok(found)
}

fn anchor(title: &str) -> String {
    title.to_lowercase().replace(' ', "-")
}
