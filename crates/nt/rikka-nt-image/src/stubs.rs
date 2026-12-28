use crate::Result;
use crate::exports::Exports;

/// The length of a system call stub.
pub const STUB_LEN: usize = 24;

/// Where a system call stub goes on behind its `syscall` instruction.
pub const STUB_RETURN_AT: usize = 20;

const NUMBER_AT: usize = 4;
const TAIL_AT: usize = 8;
const HEAD: [u8; NUMBER_AT] = [0x4c, 0x8b, 0xd1, 0xb8];
const TAIL: [u8; STUB_LEN - TAIL_AT] = [
    0xf6, 0x04, 0x25, 0x08, 0x03, 0xfe, 0x7f, 0x01, 0x75, 0x03, 0x0f, 0x05, 0xc3, 0xcd, 0x2e, 0xc3,
];
const JUMP_ABSOLUTE: [u8; 3] = [0xff, 0x24, 0x25];
const REPLACED_LEN: usize = 8;
const NO_OPERATION: u8 = 0x90;

/// A function that does nothing but enter the kernel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemCall<'a> {
    pub name: &'a str,
    pub number: u32,
    pub address: u32,
}

pub(crate) fn find<'a>(bytes: &'a [u8], exports: &Exports<'a>) -> Result<Vec<SystemCall<'a>>> {
    let mut found = Vec::new();
    for export in exports.iter() {
        let export = export?;
        let start = export.address as usize;
        let Some(code) = bytes.get(start..start + STUB_LEN) else {
            continue;
        };
        let (Some(number), Ok(name)) = (number(code), std::str::from_utf8(export.name)) else {
            continue;
        };
        found.push(SystemCall {
            name,
            number,
            address: export.address,
        });
    }
    found.sort_by_key(|call| (call.number, call.name));
    Ok(found)
}

pub(crate) fn all(bytes: &[u8]) -> Vec<(u32, u32)> {
    const ALIGNMENT: usize = 16;
    (0..bytes.len().saturating_sub(STUB_LEN))
        .step_by(ALIGNMENT)
        .filter_map(|at| Some((at as u32, number(&bytes[at..at + STUB_LEN])?)))
        .collect()
}

fn number(code: &[u8]) -> Option<u32> {
    let (head, rest) = code.split_first_chunk::<NUMBER_AT>()?;
    let (number, tail) = rest.split_first_chunk::<4>()?;
    let is_stub = *tail == TAIL || tail.starts_with(&JUMP_ABSOLUTE);
    (*head == HEAD && is_stub).then(|| u32::from_le_bytes(*number))
}

/// The stubs among `bytes` that jump through a pointer, as Windows has them.
pub fn restored_stubs(bytes: &[u8]) -> Vec<(usize, [u8; STUB_LEN])> {
    changed_stubs(bytes, |code, number| {
        (code[TAIL_AT..] != TAIL).then(|| {
            let mut stub = [0; STUB_LEN];
            stub[..NUMBER_AT].copy_from_slice(&HEAD);
            stub[NUMBER_AT..TAIL_AT].copy_from_slice(&number.to_le_bytes());
            stub[TAIL_AT..].copy_from_slice(&TAIL);
            stub
        })
    })
}

/// The stubs among `bytes` as Windows has them, made to jump through the
/// pointer at `entry`.
pub fn redirected_stubs(bytes: &[u8], entry: u32) -> Vec<(usize, [u8; STUB_LEN])> {
    changed_stubs(bytes, |code, number| {
        (code[TAIL_AT..] == TAIL).then(|| redirected_stub(number, entry))
    })
}

fn changed_stubs(
    bytes: &[u8],
    change: impl Fn(&[u8], u32) -> Option<[u8; STUB_LEN]>,
) -> Vec<(usize, [u8; STUB_LEN])> {
    let mut changed = Vec::new();
    let mut at = 0;
    while let Some(code) = bytes.get(at..at + STUB_LEN) {
        let Some(number) = number(code) else {
            at += 1;
            continue;
        };
        changed.extend(change(code, number).map(|stub| (at, stub)));
        at += STUB_LEN;
    }
    changed
}

/// The stub of `number` that jumps through the pointer at `entry` instead of
/// executing `syscall`.
///
/// The number stays where programs that read it from the stub expect it, and
/// so does all behind the instruction the jump replaces: hooks return there.
pub fn redirected_stub(number: u32, entry: u32) -> [u8; STUB_LEN] {
    let mut code = [0; STUB_LEN];
    code[..NUMBER_AT].copy_from_slice(&HEAD);
    code[NUMBER_AT..TAIL_AT].copy_from_slice(&number.to_le_bytes());
    code[TAIL_AT..].copy_from_slice(&TAIL);
    let (jump, target) = code[TAIL_AT..TAIL_AT + REPLACED_LEN].split_at_mut(JUMP_ABSOLUTE.len());
    jump.copy_from_slice(&JUMP_ABSOLUTE);
    let (target, rest) = target.split_at_mut(size_of::<u32>());
    target.copy_from_slice(&entry.to_le_bytes());
    rest.fill(NO_OPERATION);
    code
}
