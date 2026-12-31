use rikka_dmabuf_placement::{Memory, Placement};

struct Case {
    name: &'static str,
    offsets: &'static [u32],
    memory: Memory,
    bindings: &'static [u64],
    planes: &'static [u64],
}

const CASES: [Case; 6] = [
    Case {
        name: "one plane at the start",
        offsets: &[0],
        memory: Memory::Shared,
        bindings: &[0],
        planes: &[0],
    },
    Case {
        name: "one plane further in",
        offsets: &[65536],
        memory: Memory::Shared,
        bindings: &[65536],
        planes: &[0],
    },
    Case {
        name: "pixels and their compression metadata",
        offsets: &[0, 8_355_840],
        memory: Memory::Shared,
        bindings: &[0],
        planes: &[0, 8_355_840],
    },
    Case {
        name: "pixels, compression metadata and clear colour further in",
        offsets: &[65536, 8_421_376, 8_454_144],
        memory: Memory::Shared,
        bindings: &[0],
        planes: &[65536, 8_421_376, 8_454_144],
    },
    Case {
        name: "luma and chroma in one binding",
        offsets: &[0, 2_088_960],
        memory: Memory::Shared,
        bindings: &[0],
        planes: &[0, 2_088_960],
    },
    Case {
        name: "luma and chroma in bindings of their own",
        offsets: &[0, 2_088_960],
        memory: Memory::Disjoint,
        bindings: &[0, 2_088_960],
        planes: &[0, 0],
    },
];

fn in_buffer(placement: &Placement, memory: Memory) -> Vec<u64> {
    placement
        .planes
        .iter()
        .enumerate()
        .map(|(plane, offset)| {
            let binding = match memory {
                Memory::Shared => 0,
                Memory::Disjoint => plane,
            };
            placement.bindings[binding] + offset
        })
        .collect()
}

#[test]
fn bindings_begin_at_the_only_plane_they_hold() {
    for case in &CASES {
        let placement = Placement::at_planes(case.offsets, case.memory);
        assert_eq!(placement.bindings, case.bindings, "{}", case.name);
        assert_eq!(placement.planes, case.planes, "{}", case.name);
    }
}

#[test]
fn planes_stay_where_the_buffer_has_them() {
    for case in &CASES {
        let offsets: Vec<u64> = case.offsets.iter().copied().map(u64::from).collect();
        for placement in [
            Placement::at_planes(case.offsets, case.memory),
            Placement::at_buffer_start(case.offsets, case.memory),
        ] {
            assert_eq!(in_buffer(&placement, case.memory), offsets, "{}", case.name);
        }
    }
}
