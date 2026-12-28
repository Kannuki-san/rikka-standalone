use rikka_arm64::{Cpu, Flags};

/// Where the memory lies instructions read and write, and how much of it.
pub const MEMORY: u64 = 0x7_0000_0000;
pub const WINDOW: usize = 1 << 18;
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ value >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ value >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ value >> 31
    }
}

pub fn byte_at(offset: usize) -> u8 {
    (offset.wrapping_mul(167) ^ (offset >> 7).wrapping_mul(13)) as u8
}

fn whole(random: &mut Random) -> u64 {
    let value = random.next();
    match random.next() % 10 {
        0 => 0,
        1 => u64::MAX,
        2 => 1 << (value % 64),
        3 => (1 << (value % 64)) - 1,
        4 | 5 => value % 80,
        6 => value as u32 as u64,
        _ => value,
    }
}

fn single(random: &mut Random) -> u32 {
    const SPECIAL: [u32; 16] = [
        0,
        0x8000_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x3f00_0000,
        0x4020_0000,
        0xc020_0000,
        0x7f80_0000,
        0xff80_0000,
        0x7fc0_1234,
        0xffc0_0001,
        0x7f80_0001,
        0x0000_0001,
        0x007f_ffff,
        0x7f7f_ffff,
        0x4f00_0000,
    ];
    let value = random.next();
    match random.next() % 4 {
        0 => SPECIAL[value as usize % SPECIAL.len()],
        1 => ((value % 4001) as f32 / 8.0 - 250.0).to_bits(),
        2 => (value as u32 & 0x807f_ffff) | (110 + (value >> 40) as u32 % 40) << 23,
        _ => value as u32,
    }
}

fn double(random: &mut Random) -> u64 {
    const SPECIAL: [u64; 14] = [
        0,
        1 << 63,
        0x3ff0_0000_0000_0000,
        0xbff0_0000_0000_0000,
        0x3fe0_0000_0000_0000,
        0x4004_0000_0000_0000,
        0x7ff0_0000_0000_0000,
        0xfff0_0000_0000_0000,
        0x7ff8_0000_0000_1234,
        0x7ff0_0000_0000_0001,
        1,
        0x000f_ffff_ffff_ffff,
        0x7fef_ffff_ffff_ffff,
        0x43e0_0000_0000_0000,
    ];
    let value = random.next();
    match random.next() % 4 {
        0 => SPECIAL[value as usize % SPECIAL.len()],
        1 => ((value % 4001) as f64 / 8.0 - 250.0).to_bits(),
        2 => (value & 0x800f_ffff_ffff_ffff) | (1003 + (value >> 52) % 40) << 52,
        _ => value,
    }
}

fn vector(random: &mut Random) -> u128 {
    let mut half = || match random.next() % 4 {
        0 => u64::from(single(random)) | u64::from(single(random)) << 32,
        1 => double(random),
        2 => whole(random),
        _ => random.next(),
    };
    u128::from(half()) | u128::from(half()) << 64
}

fn is_memory(word: u32) -> bool {
    word >> 27 & 1 != 0 && word >> 25 & 1 == 0 && word >> 28 & 1 == 0 || word >> 25 & 5 == 4
}

/// The registers an instruction finds, out of a number alone. It is how those
/// were made that the samples were recorded with.
pub fn before(seed: u32, word: u32) -> Cpu {
    let mut random = Random(u64::from(seed) << 32 | u64::from(word));
    let mut cpu = Cpu::new();
    cpu.x = std::array::from_fn(|_| whole(&mut random));
    cpu.v = std::array::from_fn(|_| vector(&mut random));
    cpu.flags = Flags::from_bits((random.next() & 15) as u8);
    let middle = MEMORY + WINDOW as u64 / 2;
    cpu.x[31] = middle;
    if is_memory(word) {
        cpu.x[(word >> 16 & 31) as usize] = random.next() % 512;
        cpu.x[(word >> 5 & 31) as usize] = middle + (random.next() % 64) * 16;
    }
    cpu
}
