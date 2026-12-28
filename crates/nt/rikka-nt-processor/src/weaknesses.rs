use crate::bits::bits;
use crate::leaves::{Leaves, Registers, flag};

/// What the system does about the ways to read memory by speculation, as
/// Windows tells it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Weaknesses {
    /// `SYSTEM_SPECULATION_CONTROL_INFORMATION`.
    pub control: [u32; 2],
    /// `SYSTEM_KERNEL_VA_SHADOW_INFORMATION`.
    pub address_shadow: u32,
}

const IS_SAFE: &str = "Not affected";

fn flags(known: &[(u32, bool)]) -> u32 {
    bits(known) as u32
}

struct Report(Option<String>);

impl Report {
    fn is_known(&self) -> bool {
        self.0.is_some()
    }

    fn says(&self, words: &str) -> bool {
        self.0.as_ref().is_some_and(|text| text.contains(words))
    }

    fn is_safe(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|text| text.trim().starts_with(IS_SAFE))
    }

    fn part(&self, name: &str) -> Option<&str> {
        let parts = self.0.as_ref()?.split([';', ',']);
        parts
            .map(str::trim)
            .find_map(|part| part.strip_prefix(name))
            .map(str::trim)
    }
}

impl Weaknesses {
    /// Finds them out from the processor and the reports of Linux, which are
    /// read by the names they have in `/sys/devices/system/cpu/vulnerabilities`.
    pub fn find<A: Fn(u32, u32) -> Registers>(
        leaves: &Leaves<A>,
        read: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let report = |name: &str| Report(read(name));
        let [branches, stores, buffers, devices, tables, faults] = [
            "spectre_v2",
            "spec_store_bypass",
            "mds",
            "mmio_stale_data",
            "meltdown",
            "l1tf",
        ]
        .map(report);
        let has_barriers =
            leaves.has(flag::SPECULATION_BARRIERS) || leaves.has(flag::AMD_SPECULATION_BARRIERS);
        let has_prediction_barrier =
            leaves.has(flag::SPECULATION_BARRIERS) || leaves.has(flag::AMD_PREDICTION_BARRIER);
        let has_thread_barriers =
            leaves.has(flag::THREAD_BARRIERS) || leaves.has(flag::AMD_THREAD_BARRIERS);
        let has_store_bypass = leaves.has(flag::STORE_BYPASS) || leaves.has(flag::AMD_STORE_BYPASS);
        let guards_branches = branches
            .part("IBPB:")
            .is_some_and(|state| state != "disabled");
        let is_store_bypass_off =
            stores.says("Speculative Store Bypass disabled") && !stores.says("via prctl");
        const CLEARS: &str = "Mitigation: Clear CPU buffers";
        let history = branches.part("BHI:");
        let is_history_guarded =
            history.is_some_and(|state| state != IS_SAFE && !state.starts_with("Vulnerable"));
        let is_device_safe = devices.is_safe();
        let control = [
            flags(&[
                (0, guards_branches),
                (1, !guards_branches && has_prediction_barrier),
                (2, !has_prediction_barrier),
                (3, has_barriers),
                (4, has_prediction_barrier),
                (5, has_barriers),
                (6, has_thread_barriers),
                (7, leaves.has(flag::GUARDS_EXECUTION)),
                (8, true),
                (9, has_store_bypass),
                (10, is_store_bypass_off),
                (12, stores.is_known() && !stores.is_safe()),
                (14, branches.says("Retpolines")),
                (16, branches.says("Enhanced")),
                (17, faults.is_known()),
                (18, faults.is_safe()),
                (23, branches.is_known()),
                (24, buffers.is_safe()),
                (25, buffers.says(CLEARS)),
                (26, buffers.is_known()),
            ]),
            flags(&[
                (0, is_device_safe),
                (1, is_device_safe),
                (2, is_device_safe),
                (3, devices.says(CLEARS)),
                (4, devices.is_known()),
                (5, is_history_guarded),
                (11, tables.is_known()),
                (12, tables.is_safe()),
            ]),
        ];
        let is_shadowed = tables.says("Mitigation: PTI");
        let address_shadow = flags(&[
            (0, is_shadowed),
            (2, is_shadowed && leaves.has(flag::CONTEXT_IDENTIFIERS)),
            (3, is_shadowed && leaves.has(flag::FORGETS_BY_CONTEXT)),
            (4, tables.is_known() && !tables.is_safe()),
            (5, tables.is_known()),
            (12, leaves.has(flag::FLUSHES_CACHE)),
            (13, faults.says("PTE Inversion")),
        ]);
        Self {
            control,
            address_shadow,
        }
    }
}
