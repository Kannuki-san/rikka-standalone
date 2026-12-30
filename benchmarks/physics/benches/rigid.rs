use std::process::ExitCode;

use bench_report::{BatchSize, Comparison, Mode, Result, Suite};
use physics_bench::{Box3d, Bullet, Engine, Jolt, Rapier, Rikka, SCENES, Scene, Size, Stage};

const SAMPLES: Mode = Mode::OncePerSample { samples: 10 };

fn main() -> ExitCode {
    Suite::run("physics", |suite| {
        let cores = suite.physical_cores()?;
        for scene in SCENES {
            suite.compare(&format!("one-thread/{}", scene.name), SAMPLES, |case| {
                simulate::<Rikka>(case, scene, 1)?;
                simulate::<Box3d>(case, scene, 1)?;
                simulate::<Jolt>(case, scene, 1)?;
                simulate::<Rapier>(case, scene, 1)?;
                simulate::<Bullet>(case, scene, 1)
            })?;
        }
        for scene in SCENES {
            suite.compare(&format!("all-cores/{}", scene.name), SAMPLES, |case| {
                simulate::<Rikka>(case, scene, cores)?;
                simulate::<Box3d>(case, scene, cores)?;
                simulate::<Jolt>(case, scene, cores)?;
                simulate::<Rapier>(case, scene, cores)
            })?;
        }
        Ok(())
    })
}

fn simulate<E: Engine>(case: &mut Comparison<'_>, scene: &Scene, workers: usize) -> Result<()> {
    let timed = scene.steps(Size::Full) - 1;
    case.engine_over(E::NAME, timed, |bencher| {
        bencher.iter_batched(
            || {
                let mut stage =
                    Stage::new::<E>(scene, Size::Full, workers).expect("scene should build");
                stage.step().expect("first step should run");
                stage
            },
            |mut stage| {
                stage.run(timed).expect("scene should step");
                stage
            },
            BatchSize::PerIteration,
        );
    })
}
