use std::collections::BTreeMap;

use rikka_nt_shared::Private;

const SHARED_REGION: std::ops::Range<usize> = 0x6800_0000_0000..0x6840_0000_0000;

fn is_shared<T>(value: &T) -> bool {
    SHARED_REGION.contains(&(std::ptr::from_ref(value) as usize))
}

#[test]
fn private_blocks_come_from_elsewhere() {
    let shared = {
        let _shared = Private::leave();
        Box::new(1)
    };
    let private = {
        let _private = Private::enter();
        Box::new(2)
    };
    assert!(is_shared(&*shared));
    assert!(!is_shared(&*private));
}

#[test]
fn blocks_keep_what_they_hold_across_threads() {
    let threads: Vec<_> = (0..8u64)
        .map(|seed| {
            std::thread::spawn(move || {
                let mut state = seed * 7919 + 1;
                let mut kept = BTreeMap::new();
                for step in 0..40_000u64 {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1);
                    let key = state >> 32 & 0x3ff;
                    let len = match state >> 60 {
                        0 => (state >> 20 & 0x3_ffff) as usize,
                        1..4 => (state >> 20 & 0x3fff) as usize,
                        _ => (state >> 20 & 0xff) as usize,
                    };
                    kept.insert(key, (vec![step as u8; len], step as u8));
                    if let Some((bytes, mark)) = kept.remove(&(state >> 12 & 0x3ff)) {
                        assert!(bytes.iter().all(|byte| *byte == mark));
                    }
                }
                kept
            })
        })
        .collect();
    for thread in threads {
        let kept = thread.join().expect("thread runs through");
        for (bytes, mark) in kept.into_values() {
            assert!(bytes.iter().all(|byte| *byte == mark));
        }
    }
}

#[test]
fn growing_keeps_contents() {
    let mut numbers = Vec::new();
    for number in 0..3_000_000u32 {
        numbers.push(number);
    }
    assert!(
        numbers
            .iter()
            .enumerate()
            .all(|(at, number)| at as u32 == *number)
    );
}

#[test]
fn blocks_are_aligned() {
    use std::alloc::{Layout, alloc, dealloc};
    for bits in 0..=16 {
        for len in [1usize, 100, 5000, 70_000] {
            let layout = Layout::from_size_align(len, 1 << bits).expect("layout is valid");
            let block = unsafe { alloc(layout) };
            assert_eq!(block as usize % layout.align(), 0);
            unsafe { dealloc(block, layout) };
        }
    }
}
