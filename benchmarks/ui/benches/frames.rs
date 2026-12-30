use std::process::ExitCode;

use bench_report::{BatchSize, Comparison, Mode, Result, Suite};
use ui_frontends::{Egui, Frontend, Gpui, GpuiFast, Iced, Rikka, Screen};
use ui_scene::{CELL_COUNTS, Grid, Motion, Table};

const ROWS: usize = 1_000;

const MANY_ROWS: usize = 10_000;

const OPERATION_SAMPLES: Mode = Mode::OncePerSample { samples: 40 };

#[derive(Clone, Copy)]
struct Operation {
    name: &'static str,
    rows: usize,
    change: fn(&mut Table),
}

const OPERATIONS: [Operation; 9] = [
    Operation {
        name: "create-rows",
        rows: 0,
        change: |table| table.run(ROWS),
    },
    Operation {
        name: "replace-all-rows",
        rows: ROWS,
        change: |table| table.run(ROWS),
    },
    Operation {
        name: "partial-update",
        rows: ROWS,
        change: Table::update,
    },
    Operation {
        name: "select-row",
        rows: ROWS,
        change: |table| table.select(second_row(table)),
    },
    Operation {
        name: "swap-rows",
        rows: ROWS,
        change: Table::swap_rows,
    },
    Operation {
        name: "remove-row",
        rows: ROWS,
        change: |table| table.remove(second_row(table)),
    },
    Operation {
        name: "create-many-rows",
        rows: 0,
        change: |table| table.run(MANY_ROWS),
    },
    Operation {
        name: "append-rows",
        rows: ROWS,
        change: |table| table.add(ROWS),
    },
    Operation {
        name: "clear-rows",
        rows: ROWS,
        change: Table::clear,
    },
];

fn main() -> ExitCode {
    Suite::run("ui-frames", |suite| {
        for operation in OPERATIONS {
            suite.compare(
                &format!("table/{}", operation.name),
                OPERATION_SAMPLES,
                |case| {
                    change_table::<Rikka>(case, "rikka", operation)?;
                    change_table::<Gpui>(case, "gpui", operation)?;
                    change_table::<GpuiFast>(case, "gpui-fast", operation)?;
                    change_table::<Egui>(case, "egui", operation)?;
                    change_table::<Iced>(case, "iced", operation)
                },
            )?;
        }
        for motion in [Motion::Anim, Motion::One] {
            for count in CELL_COUNTS {
                let grid = Grid::new(count, motion);
                suite.compare(
                    &format!("cells/{count}-{}", motion.name()),
                    Mode::Repeated,
                    |case| {
                        animate_grid::<Rikka>(case, "rikka", &grid)?;
                        animate_grid::<Gpui>(case, "gpui", &grid)?;
                        animate_grid::<GpuiFast>(case, "gpui-fast", &grid)?;
                        animate_grid::<Egui>(case, "egui", &grid)?;
                        animate_grid::<Iced>(case, "iced", &grid)
                    },
                )?;
            }
        }
        Ok(())
    })
}

fn second_row(table: &Table) -> usize {
    table.rows[1].id
}

fn warmed<F: Frontend>(rows: usize) -> F {
    let mut frontend = F::open(F::host(), Screen::Table(Table::with_rows(ROWS)));
    frontend.update(|screen| *screen = Screen::Table(Table::with_rows(rows)));
    frontend
}

fn change_table<F: Frontend>(
    case: &mut Comparison<'_>,
    name: &str,
    operation: Operation,
) -> Result<()> {
    case.engine(name, |bencher| {
        bencher.iter_batched_ref(
            || warmed::<F>(operation.rows),
            |frontend| frontend.update(|screen| (operation.change)(screen.table())),
            BatchSize::PerIteration,
        );
    })
}

fn animate_grid<F: Frontend>(case: &mut Comparison<'_>, name: &str, grid: &Grid) -> Result<()> {
    let mut frontend = F::open(F::host(), Screen::Grid(grid.clone()));
    case.engine(name, |bencher| {
        bencher.iter(|| frontend.update(|screen| screen.grid().advance()));
    })
}
