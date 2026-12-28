const TARGETS: usize = 1 << 16;
const WINDOW: i32 = 0xffff;
const REACH: i32 = 1023;
const ADDRESS_LEN: usize = 4;
const TAIL: usize = 16;

#[derive(Debug, Default)]
pub(super) struct Calls(Vec<i32>);

enum Instruction {
    Addressing { opcode: usize, reach: i32 },
    Jump,
    Other,
}

impl Instruction {
    #[inline(always)]
    fn at(code: &[u8]) -> Self {
        let long = Self::Addressing {
            opcode: 3,
            reach: REACH,
        };
        match *code {
            [0x48, 0x8b, 0x05 | 0x0d, ..] => long,
            [0x48 | 0x4c, 0x8d, mode, ..] if mode & 7 == 5 => long,
            [0xf0, 0x83, 0x05, ..] => long,
            [0xe8, ..] => Self::Addressing {
                opcode: 1,
                reach: REACH / 2,
            },
            [0xff, 0x15, ..] => Self::Addressing {
                opcode: 2,
                reach: REACH,
            },
            [0xe9, ..] => Self::Jump,
            _ => Self::Other,
        }
    }
}

impl Calls {
    pub(super) fn make_relative(&mut self, output: &mut [u8]) {
        const JUMP_LEN: usize = 5;
        if output.len() <= TAIL + 1 {
            return;
        }
        self.0.clear();
        self.0.resize(TARGETS, -WINDOW - 1);
        let mut last_code = -REACH - 1;
        let end = output.len() - TAIL;
        let mut at = 1;
        while at < end {
            let (opcode, reach) = match Instruction::at(&output[at..]) {
                Instruction::Other => {
                    at += 1;
                    continue;
                }
                Instruction::Jump => {
                    at += JUMP_LEN;
                    continue;
                }
                Instruction::Addressing { opcode, reach } => (opcode, reach),
            };
            let position = at as i32;
            let Some(address) = output[at + opcode..].first_chunk_mut::<ADDRESS_LEN>() else {
                return;
            };
            if position - last_code <= reach {
                let relative = i32::from_le_bytes(*address).wrapping_sub(position);
                *address = relative.to_le_bytes();
            }
            let target =
                (position as u16).wrapping_add(u16::from_le_bytes([address[0], address[1]]));
            let used = &mut self.0[usize::from(target)];
            let end_of_address = position + (opcode + ADDRESS_LEN - 1) as i32;
            if end_of_address - *used <= WINDOW {
                last_code = end_of_address;
            }
            *used = end_of_address;
            at += opcode + ADDRESS_LEN;
        }
    }
}
