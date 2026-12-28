use rikka_nt_processor::Weaknesses;

use crate::support::{CORE_I5_8400, CORE_I5_12400, Processor};

fn find(processor: Processor, reports: &[(&str, &str)]) -> Weaknesses {
    Weaknesses::find(&processor.leaves(), |name| {
        let found = reports.iter().find(|(known, _)| *known == name);
        found.map(|(_, text)| format!("{text}\n"))
    })
}

fn has<const COUNT: usize>(word: u32, bits: [u32; COUNT]) -> [bool; COUNT] {
    bits.map(|bit| word & 1 << bit != 0)
}

#[test]
fn an_affected_processor_is_told_with_its_guards() {
    let found = find(
        CORE_I5_8400,
        &[
            (
                "spectre_v2",
                "Mitigation: IBRS; IBPB: conditional; STIBP: disabled; BHI: Not affected",
            ),
            (
                "spec_store_bypass",
                "Mitigation: Speculative Store Bypass disabled via prctl",
            ),
            ("mds", "Mitigation: Clear CPU buffers; SMT disabled"),
            (
                "mmio_stale_data",
                "Mitigation: Clear CPU buffers; SMT disabled",
            ),
            ("meltdown", "Mitigation: PTI"),
            ("l1tf", "Mitigation: PTE Inversion; VMX: cache flushes"),
        ],
    );
    let [first, second] = found.control;
    assert_eq!(has(first, [0, 1, 2, 16]), [true, false, false, false]);
    assert_eq!(has(first, [9, 10, 12]), [true, false, true]);
    assert_eq!(has(first, [17, 18]), [true, false]);
    assert_eq!(has(first, [24, 25, 26]), [false, true, true]);
    assert_eq!(has(second, [0, 3, 5, 12]), [false, true, false, false]);
    assert_eq!(found.address_shadow, 0b11_0000_0011_1101);
}

#[test]
fn a_safe_processor_is_told_as_safe() {
    let found = find(
        CORE_I5_12400,
        &[
            (
                "spectre_v2",
                "Mitigation: Enhanced / Automatic IBRS; IBPB: conditional; BHI: BHI_DIS_S",
            ),
            ("mds", "Not affected"),
            ("mmio_stale_data", "Not affected"),
            ("meltdown", "Not affected"),
            ("l1tf", "Not affected"),
        ],
    );
    let [first, second] = found.control;
    assert_eq!(has(first, [0, 16, 18, 24]), [true; 4]);
    assert_eq!(has(first, [12, 25]), [false; 2]);
    assert_eq!(has(second, [0, 1, 2, 5, 11, 12]), [true; 6]);
    assert_eq!(has(found.address_shadow, [0, 4, 5]), [false, false, true]);
}

#[test]
fn what_linux_does_not_tell_is_not_claimed() {
    let found = find(CORE_I5_8400, &[]);
    let [first, second] = found.control;
    assert_eq!(has(first, [0, 12, 17, 18, 23, 24, 25, 26]), [false; 8]);
    assert_eq!(second, 0);
    assert_eq!(has(found.address_shadow, [0, 4, 5]), [false; 3]);
}
