use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use rikka_nt_bias::Biased;

const MANY: u64 = 200_000;

fn add(lock: &Biased<[u64; 2]>, count: u64) {
    for _ in 0..count {
        let mut pair = lock.lock();
        let next = pair[0] + 1;
        pair[0] = next;
        std::hint::black_box(&mut *pair);
        assert_eq!(pair[1] + 1, next, "somebody else was inside");
        pair[1] = next;
    }
}

#[test]
fn a_usual_thread_and_visitors_never_meet() {
    const VISITORS: u64 = 3;
    const VISITS: u64 = 5_000;
    let lock = Biased::new([0; 2]);
    thread::scope(|scope| {
        scope.spawn(|| add(&lock, MANY));
        for _ in 0..VISITORS {
            scope.spawn(|| add(&lock, VISITS));
        }
    });
    assert_eq!(lock.into_inner(), [MANY + VISITORS * VISITS; 2]);
}

#[test]
fn threads_that_become_usual_in_turn_never_meet() {
    const TURNS: u64 = 40;
    const COUNT: u64 = 500;
    let lock = Biased::new([0; 2]);
    let start = Barrier::new(2);
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                for _ in 0..TURNS {
                    start.wait();
                    add(&lock, COUNT);
                }
            });
        }
    });
    assert_eq!(lock.into_inner(), [2 * TURNS * COUNT; 2]);
}

#[test]
fn more_threads_than_can_have_the_privilege_still_share() {
    const THREADS: u64 = 100;
    const COUNT: u64 = 100;
    let lock = Biased::new([0; 2]);
    for _ in 0..THREADS {
        thread::scope(|scope| {
            scope.spawn(|| add(&lock, COUNT));
        });
    }
    assert_eq!(lock.into_inner(), [THREADS * COUNT; 2]);
}

#[test]
fn a_visitor_waits_for_the_usual_thread_to_leave() {
    let lock = Biased::new([0; 2]);
    let (is_inside, has_left) = (Barrier::new(2), AtomicBool::new(false));
    thread::scope(|scope| {
        scope.spawn(|| {
            add(&lock, 1000);
            let guard = lock.lock();
            is_inside.wait();
            thread::yield_now();
            has_left.store(true, Ordering::Relaxed);
            drop(guard);
        });
        is_inside.wait();
        drop(lock.lock());
        assert!(has_left.load(Ordering::Relaxed));
    });
}

#[test]
#[should_panic(expected = "locked again")]
fn the_usual_thread_cannot_be_inside_twice() {
    let lock = Biased::new([0; 2]);
    add(&lock, 1000);
    let _outer = lock.lock();
    drop(lock.lock());
}
