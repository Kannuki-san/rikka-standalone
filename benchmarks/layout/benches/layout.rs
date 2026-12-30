use std::process::ExitCode;

use bench_report::{BatchSize, Comparison, Mode, Result, Suite};
use layout_bench::{Engine, Extent, Rikka, SCENARIOS, Spec, Taffy, Yoga};

const DISTINCT_CHANGES: u32 = 64;
const CHANGE: f32 = 0.125;

fn main() -> ExitCode {
    Suite::run("layout", |suite| {
        for scenario in SCENARIOS {
            let spec = scenario.spec();
            suite.compare(
                &format!("build/{}", scenario.name),
                Mode::Repeated,
                |case| {
                    build::<Rikka>(case, &spec)?;
                    build::<Taffy>(case, &spec)?;
                    build::<Yoga>(case, &spec)
                },
            )?;
            suite.compare(
                &format!("resize/{}", scenario.name),
                Mode::Repeated,
                |case| {
                    resize::<Rikka>(case, &spec)?;
                    resize::<Taffy>(case, &spec)?;
                    resize::<Yoga>(case, &spec)
                },
            )?;
            suite.compare(
                &format!("edit-leaf/{}", scenario.name),
                Mode::Repeated,
                |case| {
                    edit_leaf::<Rikka>(case, &spec)?;
                    edit_leaf::<Taffy>(case, &spec)?;
                    edit_leaf::<Yoga>(case, &spec)
                },
            )?;
        }
        Ok(())
    })
}

fn laid_out<E: Engine>(spec: &Spec) -> E {
    let mut engine = E::build(spec);
    engine.compute();
    engine
}

fn changes() -> impl Iterator<Item = f32> {
    (0..DISTINCT_CHANGES)
        .cycle()
        .map(|change| change as f32 * CHANGE)
}

fn build<E: Engine>(case: &mut Comparison<'_>, spec: &Spec) -> Result<()> {
    case.engine(E::NAME, |bencher| {
        bencher.iter_batched(|| (), |()| laid_out::<E>(spec), BatchSize::PerIteration);
    })
}

fn resize<E: Engine>(case: &mut Comparison<'_>, spec: &Spec) -> Result<()> {
    let width = spec.root_extent().width;
    let mut engine = laid_out::<E>(spec);
    let mut changes = changes();
    case.engine(E::NAME, |bencher| {
        bencher.iter(|| {
            engine.resize(width + changes.next().expect("changes never end"));
            engine.compute();
        });
    })
}

fn edit_leaf<E: Engine>(case: &mut Comparison<'_>, spec: &Spec) -> Result<()> {
    let leaves = spec.leaves();
    let leaf = leaves[leaves.len() / 2];
    let mut engine = laid_out::<E>(spec);
    let mut changes = changes();
    case.engine(E::NAME, |bencher| {
        bencher.iter(|| {
            let width = 10.0 + changes.next().expect("changes never end");
            engine.resize_leaf(leaf, Extent::new(width, 10.0));
            engine.compute();
        });
    })
}
