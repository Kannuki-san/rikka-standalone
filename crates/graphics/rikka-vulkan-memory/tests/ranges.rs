use rikka_test_property::{Source, check};
use rikka_vulkan_memory::{Range, Ranges};

const LEN: u64 = 1 << 20;

fn assert_apart(taken: &[Range]) {
    let mut sorted = taken.to_vec();
    sorted.sort_by_key(|range| range.offset);
    for pair in sorted.windows(2) {
        assert!(pair[0].offset + pair[0].len <= pair[1].offset, "{pair:?}");
    }
    if let Some(last) = sorted.last() {
        assert!(last.offset + last.len <= LEN);
    }
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Take { len: u64, alignment: u64 },
    GiveBack(usize),
}

fn step(source: &mut Source) -> Step {
    if source.chance(0.45) {
        return Step::GiveBack(source.below(1000));
    }
    let most = 1u64 << source.int(0..17u32);
    Step::Take {
        len: source.int(1..=most),
        alignment: 1 << source.int(0..14u32),
    }
}

#[test]
fn ranges_never_overlap_and_all_of_them_come_back() {
    let steps = |source: &mut Source| source.vec(1..400, step);
    check(steps, |steps| {
        let mut ranges = Ranges::new(LEN);
        let mut taken: Vec<Range> = Vec::new();
        for step in steps.iter() {
            match *step {
                Step::GiveBack(at) if !taken.is_empty() => {
                    ranges.give_back(taken.swap_remove(at % taken.len()));
                }
                Step::GiveBack(_) => {}
                Step::Take { len, alignment } => {
                    if let Some(range) = ranges.take(len, alignment) {
                        assert_eq!((range.len, range.offset % alignment), (len, 0));
                        taken.push(range);
                    }
                }
            }
            assert_eq!(
                ranges.taken(),
                taken.iter().map(|range| range.len).sum::<u64>()
            );
        }
        assert_apart(&taken);
        for range in taken {
            ranges.give_back(range);
        }
        assert!(ranges.is_empty());
        let whole = ranges.take(LEN, 1).expect("everything has joined again");
        assert_eq!(whole.offset, 0);
    });
}

#[test]
fn a_gap_is_found_even_where_only_its_middle_is_aligned() {
    let mut ranges = Ranges::new(300);
    let first = ranges.take(10, 1).unwrap();
    let aligned = ranges.take(44, 256).unwrap();
    assert_eq!((first.offset, aligned.offset), (0, 256));
    let between = ranges.take(246, 1).unwrap();
    assert_eq!(between.offset, 10);
    assert_eq!(ranges.take(1, 1), None);
}

#[test]
fn small_ranges_leave_large_chunks_whole() {
    let mut ranges = Ranges::new(1024);
    let small = ranges.take(64, 1).unwrap();
    let wall = ranges.take(64, 1).unwrap();
    ranges.give_back(small);
    assert_eq!(ranges.take(60, 1).unwrap().offset, 0);
    assert_eq!(ranges.take(896, 1).unwrap().offset, wall.offset + wall.len);
}

#[test]
#[should_panic(expected = "given back once")]
fn a_range_comes_back_only_once() {
    let mut ranges = Ranges::new(64);
    let range = ranges.take(8, 1).unwrap();
    ranges.give_back(range);
    ranges.give_back(range);
}
