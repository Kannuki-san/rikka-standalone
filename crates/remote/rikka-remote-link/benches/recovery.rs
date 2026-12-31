use std::hint::black_box;
use std::time::Instant;

use rikka_remote_link::Cauchy;
use rikka_test_bench::{Arguments, Timings, micros};

const SAMPLES: usize = 400;
const SHARD_BYTES: usize = 1200;
const BLOCKS: [(usize, usize); 4] = [(20, 4), (100, 5), (100, 20), (100, 50)];

fn main() {
    let arguments = Arguments::read();
    for (data, parity) in BLOCKS {
        for lost in [1, parity] {
            let name = format!("{data}+{parity} shards, {lost} lost");
            if arguments.picks(&name) {
                let times = restore(data, parity, lost);
                println!(
                    "{name}: median {:.1} µs, p99 {:.1} µs",
                    micros(times.median()),
                    micros(times.percentile(0.99))
                );
            }
        }
    }
}

fn restore(data: usize, parity: usize, lost: usize) -> Timings {
    let originals: Vec<Vec<u8>> = (0..data)
        .map(|shard| {
            (0..SHARD_BYTES)
                .map(|byte| (byte * 31 + shard * 7) as u8)
                .collect()
        })
        .collect();
    let sources: Vec<&[u8]> = originals.iter().map(Vec::as_slice).collect();
    let coder = Cauchy::new(data, parity).expect("the block fits");
    let mut parities = vec![Vec::new(); parity];
    coder
        .encode(&sources, &mut parities)
        .expect("the shards are even");
    let mut received: Vec<Option<Vec<u8>>> =
        originals.into_iter().chain(parities).map(Some).collect();
    for index in 0..lost {
        received[index * data / lost] = None;
    }

    (0..SAMPLES)
        .map(|_| {
            let mut shards = received.clone();
            let started = Instant::now();
            coder
                .reconstruct(black_box(&mut shards))
                .expect("enough shards arrived");
            started.elapsed()
        })
        .collect()
}
