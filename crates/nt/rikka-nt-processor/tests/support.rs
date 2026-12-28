use rikka_nt_processor::{Leaves, Registers};

type Told = (u32, u32, [u32; 4]);

const INTEL: [u32; 3] = [0x756e_6547, 0x6c65_746e, 0x4965_6e69];
const AMD: [u32; 3] = [0x6874_7541, 0x444d_4163, 0x6974_6e65];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Processor(&'static [Told]);

const fn first(highest: u32, [ebx, ecx, edx]: [u32; 3]) -> Told {
    (0, 0, [highest, ebx, ecx, edx])
}

pub(crate) const CORE_I5_8400: Processor = Processor(&[
    first(0x16, INTEL),
    (1, 0, [0x0009_06ea, 0x0010_0800, 0x7ffa_fbff, 0xbfeb_fbff]),
    (7, 0, [0, 0x029c_67af, 0, 0x9c00_2400]),
    (0xd, 1, [0xf, 0, 0, 0]),
    (0x8000_0000, 0, [0x8000_0008, 0, 0, 0]),
    (0x8000_0001, 0, [0, 0, 0x121, 0x2c10_0800]),
    (0x8000_0008, 0, [0x3027, 0, 0, 0]),
]);

pub(crate) const CORE_I5_12400: Processor = Processor(&[
    first(0x20, INTEL),
    (1, 0, [0x0009_0675, 0x0080_0800, 0x7ffa_fbff, 0xbfeb_fbff]),
    (7, 0, [2, 0x239c_27a9, 0x98c0_27ac, 0xfc1c_c410]),
    (0xd, 1, [0xf, 0, 0, 0]),
    (0x8000_0000, 0, [0x8000_0008, 0, 0, 0]),
    (0x8000_0001, 0, [0, 0, 0x121, 0x2c10_0800]),
    (0x8000_0008, 0, [0x3027, 0, 0, 0]),
]);

pub(crate) const RYZEN_7_7700X: Processor = Processor(&[
    first(0x10, AMD),
    (1, 0, [0x00a6_0f12, 0x0010_0800, 0x7ef8_320b, 0x178b_fbff]),
    (7, 0, [1, 0xf1bf_97a9, 0x0040_5fce, 0x1000_0010]),
    (0xd, 1, [0xf, 0, 0, 0]),
    (0x8000_0000, 0, [0x8000_0028, 0, 0, 0]),
    (0x8000_0001, 0, [0, 0, 0x75c2_37ff, 0x2fd3_fbff]),
    (0x8000_0008, 0, [0x3030, 0x791e_f257, 0, 0]),
]);

pub(crate) const PLAIN_VIRTUAL_MACHINE: Processor = Processor(&[
    first(0xd, AMD),
    (1, 0, [0x0000_0f61, 0x800, 0x8000_2001, 0x078b_fbfd]),
    (0x8000_0000, 0, [0x8000_000a, 0, 0, 0]),
    (0x8000_0001, 0, [0, 0, 0x5, 0x2010_0800]),
]);

impl Processor {
    pub(crate) fn leaves(self) -> Leaves<impl Fn(u32, u32) -> Registers> {
        Leaves::new(move |leaf, part| {
            let mut told = self.0.iter();
            let found = told.find(|(known, of, _)| (*known, *of) == (leaf, part));
            let [eax, ebx, ecx, edx] = found.map_or([0; 4], |(.., told)| *told);
            Registers { eax, ebx, ecx, edx }
        })
    }
}
