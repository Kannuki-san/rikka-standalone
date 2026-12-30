use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use rikka_physics_core::{Executor, ExecutorExt, RadixSorter, Stage, WorkerPool};
use rikka_test_bench::{Stepped, step_with_workers};

const SAMPLES: usize = 10;

const EMPTY_BLOCKS: u32 = 16;

const STAGES: usize = 64;
const STAGE_BLOCKS: usize = 32;
const STAGE_ROUNDS: u64 = 64;

const UNEVEN_BLOCKS: usize = 256;
const LIGHT_ROUNDS: u64 = 200;
const HEAVY_ROUNDS: u64 = 20_000;
const HEAVY_EVERY: usize = 37;

const SORTED_ITEMS: u32 = 1 << 20;

const CASES: [Stepped; 4] = [
    Stepped {
        name: "executor-empty",
        steps: 20_000,
        prepare: empty,
    },
    Stepped {
        name: "executor-stages",
        steps: 2_000,
        prepare: stages,
    },
    Stepped {
        name: "executor-uneven",
        steps: 200,
        prepare: uneven,
    },
    Stepped {
        name: "radix-sort",
        steps: 50,
        prepare: radix_sort,
    },
];

fn main() {
    step_with_workers(&CASES, SAMPLES);
}

fn pool(workers: usize) -> WorkerPool {
    WorkerPool::builder()
        .workers(workers)
        .thread_name(|worker| format!("rikka-physics-bench-{worker}"))
        .build()
        .expect("a worker pool")
}

fn mix(value: u64) -> u64 {
    let value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn empty(workers: usize) -> Box<dyn FnMut()> {
    let pool = pool(workers);
    Box::new(move || {
        pool.run(&[Stage::new("empty", EMPTY_BLOCKS)], &|block| {
            black_box(block);
        });
    })
}

fn stages(workers: usize) -> Box<dyn FnMut()> {
    let pool = pool(workers);
    let stages = vec![Stage::new("small", STAGE_BLOCKS as u32); STAGES];
    let cells: [Vec<AtomicU64>; 2] = [0, 1].map(|side| {
        (0..STAGE_BLOCKS as u64)
            .map(|cell| AtomicU64::new(cell + side))
            .collect()
    });
    Box::new(move || {
        pool.run(&stages, &|block| {
            let stage = block.stage as usize;
            let index = block.index as usize;
            let (read, write) = (&cells[stage % 2], &cells[(stage + 1) % 2]);
            let beside = read[(index + 1) % STAGE_BLOCKS].load(Relaxed);
            let mut value = read[index].load(Relaxed) ^ beside;
            for round in 0..STAGE_ROUNDS {
                value = mix(value + round);
            }
            write[index].store(value, Relaxed);
        });
    })
}

fn uneven(workers: usize) -> Box<dyn FnMut()> {
    let pool = pool(workers);
    let results: Vec<AtomicU64> = (0..UNEVEN_BLOCKS).map(|_| AtomicU64::new(0)).collect();
    let rounds = |block: usize| match block.is_multiple_of(HEAVY_EVERY) {
        true => HEAVY_ROUNDS,
        false => LIGHT_ROUNDS * (1 + mix(block as u64) % 8),
    };
    Box::new(move || {
        pool.for_each(UNEVEN_BLOCKS as u32, |block| {
            let index = block.index as usize;
            let mut value = results[index].load(Relaxed);
            for round in 0..rounds(index) {
                value = mix(value ^ round);
            }
            results[index].store(value, Relaxed);
        });
    })
}

fn radix_sort(workers: usize) -> Box<dyn FnMut()> {
    let pool = pool(workers);
    let input: Vec<(u64, u32)> = (0..SORTED_ITEMS)
        .map(|payload| (mix(u64::from(payload)) >> 20, payload))
        .collect();
    let mut sorter = RadixSorter::new();
    let mut items = input.clone();
    let mut scratch = input.clone();
    Box::new(move || {
        items.copy_from_slice(&input);
        sorter.par_sort(&pool, &mut items, &mut scratch, |item| item.0);
    })
}
