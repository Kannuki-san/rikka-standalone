mod ragdoll_rain;
mod rain;
mod sleep;

use rikka_physics_rigid::{Result, RigidWorld};
use rikka_test_bench::{Stepped, step_with_workers};

const SAMPLES: usize = 5;
const TIME_STEP: f32 = 1.0 / 60.0;
const SUBSTEPS: u32 = 4;

const CASES: [Stepped; 3] = [
    Stepped {
        name: "rain",
        steps: 400,
        prepare: rain::prepare,
    },
    Stepped {
        name: "ragdoll-rain",
        steps: 400,
        prepare: ragdoll_rain::prepare,
    },
    Stepped {
        name: "sleep",
        steps: 300,
        prepare: sleep::prepare,
    },
];

fn main() {
    step_with_workers(&CASES, SAMPLES);
}

fn scene<S: 'static>(
    workers: usize,
    populate: impl FnOnce(&mut RigidWorld) -> Result<S>,
    mut change: impl FnMut(&mut S, &mut RigidWorld, u32) -> Result<()> + 'static,
) -> Box<dyn FnMut()> {
    let mut world = RigidWorld::builder()
        .workers(workers)
        .substeps(SUBSTEPS)
        .sleeping(true)
        .build()
        .expect("a world");
    let mut state = populate(&mut world).expect("the scene builds");
    let mut steps = 0;
    Box::new(move || {
        change(&mut state, &mut world, steps).expect("the scene steps");
        world.step(TIME_STEP);
        steps += 1;
    })
}
