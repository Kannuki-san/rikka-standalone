use rikka_nt_processor::{Abilities, CounterReading, Virtualization, Way};

use crate::support::{
    CORE_I5_8400, CORE_I5_12400, PLAIN_VIRTUAL_MACHINE, Processor, RYZEN_7_7700X,
};

const RDTSCP: usize = 32;
const RDPID: usize = 33;

const USUAL: Way = Way {
    kept_registers: 0x7,
    opens_segment_bases: true,
    tells_numbers: true,
    virtualization: Virtualization {
        is_on: true,
        translates_addresses: true,
    },
};

fn shared(processor: Processor, way: Way) -> Vec<usize> {
    Abilities::find(&processor.leaves(), way).shared().collect()
}

#[test]
fn programs_hear_of_what_the_processor_has() {
    let of_all = [2, 3, 6, 8, 9, 10, 12, 13, 14];
    let usual = [17, 20, 21, 22, 23, 28, 32, 36, 37, 38, 39, 40, 42, 60];
    let bare = Way {
        opens_segment_bases: true,
        tells_numbers: true,
        ..Way::default()
    };
    let with_long_vectors = Way {
        kept_registers: 0xe7,
        ..USUAL
    };
    for (name, processor, way, more) in [
        ("i5-8400", CORE_I5_8400, USUAL, usual.to_vec()),
        (
            "i5-12400",
            CORE_I5_12400,
            USUAL,
            [&usual[..], &[RDPID, 61]].concat(),
        ),
        (
            "Ryzen 7 7700X",
            RYZEN_7_7700X,
            with_long_vectors,
            [&usual[..], &[RDPID, 35, 41]].concat(),
        ),
        ("virtual machine", PLAIN_VIRTUAL_MACHINE, bare, vec![22, 23]),
    ] {
        let mut expected = [&of_all[..], &more].concat();
        expected.sort_unstable();
        assert_eq!(shared(processor, way), expected, "{name}");
    }
}

#[test]
fn vectors_linux_does_not_keep_are_not_offered() {
    let vectors = |kept_registers| {
        let way = Way {
            kept_registers,
            ..USUAL
        };
        let mut found = shared(RYZEN_7_7700X, way);
        found.retain(|number| (39..=41).contains(number));
        found
    };
    assert_eq!(vectors(0xe7), [39, 40, 41]);
    assert_eq!(vectors(0x7), [39, 40]);
    assert!(vectors(0x3).is_empty());
}

#[test]
fn numbers_that_mean_something_else_are_not_offered() {
    let way = Way {
        tells_numbers: false,
        ..USUAL
    };
    let abilities = Abilities::find(&CORE_I5_12400.leaves(), way);
    assert!(
        !abilities
            .shared()
            .any(|number| [RDTSCP, RDPID].contains(&number))
    );
    assert_eq!(abilities.counter, CounterReading::Numbered);
}

#[test]
fn the_counter_is_read_without_missing_instructions() {
    let counter = |processor: Processor| Abilities::find(&processor.leaves(), USUAL).counter;
    assert_eq!(counter(CORE_I5_8400), CounterReading::Numbered);
    assert_eq!(counter(PLAIN_VIRTUAL_MACHINE), CounterReading::Fenced);
}

#[test]
fn the_kernel_keeps_the_same_facts() {
    const AMD: u64 = 1 << 21;
    const INTEL: u64 = 1 << 24;
    const XSTATE: u64 = 1 << 23;
    const NUMBERED_COUNTER: u64 = 1 << 34;
    let kernel = |processor: Processor| {
        let found = Abilities::find(&processor.leaves(), USUAL).kernel();
        found & (AMD | INTEL | XSTATE | NUMBERED_COUNTER)
    };
    assert_eq!(kernel(CORE_I5_8400), INTEL | XSTATE | NUMBERED_COUNTER);
    assert_eq!(kernel(RYZEN_7_7700X), AMD | XSTATE | NUMBERED_COUNTER);
    assert_eq!(kernel(PLAIN_VIRTUAL_MACHINE), AMD);
}

#[test]
fn virtualization_is_what_linux_says_of_it() {
    let read = |information| {
        let found = Virtualization::read(information);
        (found.is_on, found.translates_addresses)
    };
    let intel = "flags\t\t: fpu vmx est\nvmx flags\t: vnmi ept vpid\nbugs\t\t: l1tf\n";
    assert_eq!(read(intel), (true, true));
    assert_eq!(read("flags\t\t: fpu svm npt lbrv\n"), (true, true));
    assert_eq!(read("flags\t\t: fpu svm\n"), (true, false));
    assert_eq!(
        read("model name\t: vmx ept\nflags\t\t: est\n"),
        (false, false)
    );
}
