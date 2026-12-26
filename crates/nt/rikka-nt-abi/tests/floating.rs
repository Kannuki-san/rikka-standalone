use rikka_nt_abi::FloatingState;

const ONE: [u64; 2] = [1 << 63, 0x3fff];
const INFINITY: [u64; 2] = [1 << 63, 0x7fff];

fn loaded(status: u16, tag: u8, registers: &[[u64; 2]]) -> FloatingState {
    let mut state = FloatingState {
        status,
        tag,
        ..FloatingState::INITIAL
    };
    state.x87[..registers.len()].copy_from_slice(registers);
    state
}

#[test]
fn tags_say_what_registers_hold() {
    let empty = FloatingState::INITIAL.to_saved();
    assert_eq!(empty[2], 0xffff);

    let top_is_five = 5 << 11;
    let state = loaded(top_is_five, 0b1110_0000, &[ONE, [0, 0], INFINITY]);
    let (valid, zero, special) = (0, 1, 2);
    let expected = valid << 10 | zero << 12 | special << 14 | 0x3ff;
    assert_eq!(state.to_saved()[2], expected);
}

#[test]
fn saved_registers_load_again() {
    let mut state = loaded(3 << 11, 0b0001_1000, &[ONE, INFINITY]);
    state.opcode = 0x123;
    state.error_offset = 0x40_1000;
    state.error_selector = 0x23;
    state.data_offset = 0x50_0000;
    state.data_selector = 0x2b;
    let mut other = FloatingState::INITIAL;
    other.load_saved(&state.to_saved());
    assert_eq!(other.to_saved(), state.to_saved());
    assert_eq!((other.tag, other.opcode), (state.tag, state.opcode));
    assert_eq!(other.x87, state.x87);
}
