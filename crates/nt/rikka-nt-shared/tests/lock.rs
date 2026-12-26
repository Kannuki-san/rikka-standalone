use std::sync::Arc;
use std::time::Duration;

use rikka_nt_shared::{Condvar, Mutex, Private, RwLock};

fn shared<T>(value: T) -> &'static T {
    let _shared = Private::leave();
    Box::leak(Box::new(value))
}

fn split(run: impl FnOnce()) -> i32 {
    match unsafe { libc::fork() } {
        0 => {
            run();
            unsafe { libc::_exit(0) }
        }
        process => process,
    }
}

fn join(process: i32) -> i32 {
    let mut status = 0;
    unsafe { libc::waitpid(process, &raw mut status, 0) };
    status
}

#[test]
fn processes_count_together() {
    let _shared = Private::leave();
    const EACH: u64 = 50_000;
    let count = shared(Mutex::new(0u64));
    let processes: Vec<_> = (0..4)
        .map(|_| {
            split(|| {
                for _ in 0..EACH {
                    *count.lock() += 1;
                }
            })
        })
        .collect();
    for process in processes {
        assert_eq!(join(process), 0);
    }
    assert_eq!(*count.lock(), 4 * EACH);
}

#[test]
fn a_change_wakes_another_process() {
    let place = shared((Mutex::new(0), Condvar::new()));
    let process = split(|| {
        let value = place.1.wait_while(place.0.lock(), |value| *value != 1);
        drop(value);
        *place.0.lock() = 2;
        place.1.notify_all();
    });
    *place.0.lock() = 1;
    place.1.notify_all();
    let limit = Duration::from_secs(20);
    let (value, waited) = place
        .1
        .wait_timeout_while(place.0.lock(), limit, |value| *value != 2);
    assert!(!waited.timed_out());
    assert_eq!(*value, 2);
    drop(value);
    assert_eq!(join(process), 0);
}

#[test]
fn a_lock_outlives_the_process_that_held_it() {
    let lock = shared(Mutex::new(5));
    let process = split(|| std::mem::forget(lock.lock()));
    let mut before = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
    let options = libc::WEXITED | libc::WNOWAIT;
    unsafe { libc::waitid(libc::P_PID, process as u32, before.as_mut_ptr(), options) };
    assert_eq!(*lock.lock(), 5);
    assert_eq!(join(process), 0);
}

#[test]
fn readers_never_see_a_half_written_pair() {
    let _shared = Private::leave();
    let pair = Arc::new(RwLock::new((0u64, 0u64)));
    let threads: Vec<_> = (0..6)
        .map(|number| {
            let pair = pair.clone();
            std::thread::spawn(move || {
                for step in 0..20_000 {
                    if number < 2 {
                        let mut pair = pair.write();
                        pair.0 += step;
                        pair.1 += step;
                    } else {
                        let pair = pair.read();
                        assert_eq!(pair.0, pair.1);
                    }
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().expect("thread runs through");
    }
}

#[test]
fn a_lock_of_an_ended_process_nobody_waited_for_is_free() {
    let _shared = Private::leave();
    let lock = Box::leak(Box::new(Mutex::new(0)));
    let process = split(|| {
        let mut value = lock.lock();
        *value = 1;
        std::mem::forget(value);
    });
    let mut state = std::mem::MaybeUninit::uninit();
    let flags = libc::WEXITED | libc::WNOWAIT;
    unsafe { libc::waitid(libc::P_PID, process as u32, state.as_mut_ptr(), flags) };
    assert_eq!(*lock.lock(), 1);
    assert_eq!(join(process), 0);
}
